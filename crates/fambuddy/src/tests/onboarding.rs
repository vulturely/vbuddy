//! Physical setup proof, persisted MLS enrollment and durable device-scoped grants.
use super::{fixture, submit, Fixture};
use crate::{
    application::Hub,
    protocol::{DeviceCommand, ParentCommand},
    relay::{Binding, Peer},
    storage::Store,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::params;
use serde_json::{json, Value};
use uuid::Uuid;
use vulture_chat_crypto::{bootstrap::Invite, execute_state};

const ORIGIN: &str = "https://vulture.example";
struct Setup {
    fixture: Fixture,
    invite: Invite,
    account: String,
    peer: Peer,
    state: String,
    request: Value,
}
impl Setup {
    fn packet(&self) -> Vec<u8> {
        self.invite
            .seal(
                "request",
                &serde_json::to_vec(&self.request).unwrap(),
                now(),
            )
            .unwrap()
    }
    fn id(&self) -> Uuid {
        Uuid::parse_str(&self.invite.id).unwrap()
    }
    fn reply(&self, packet: &[u8]) -> Value {
        serde_json::from_slice(&self.invite.open("response", packet, now()).unwrap()).unwrap()
    }
}
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
async fn setup() -> Setup {
    let mut f = fixture().await;
    f.hub = f.hub.with_relay(ORIGIN.into()).unwrap();
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Configure {
                device: f.device,
                wake_word: "hey buddy".into(),
                muted: true,
            },
        )
        .await
        .unwrap();
    let mut store = Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let invite = Invite::parse(&store.relay_code().unwrap(), now()).unwrap();
    let account = format!("fambuddy-parent:test:{}", invite.id);
    let identity = execute_state(
        &account,
        json!({"action":"identity"}),
        None,
        (now() / 1000) as u64,
    )
    .unwrap();
    let peer = Peer {
        account_id: account.clone(),
        device_id: identity.output["deviceId"].as_str().unwrap().into(),
        fingerprint: identity.output["fingerprint"].as_str().unwrap().into(),
        key_package: identity.output["keyPackages"][0].as_str().unwrap().into(),
    };
    let request = json!({
        "version":1,"registration":Uuid::new_v4(),"channel":Uuid::new_v4(),
        "origin":ORIGIN,"credential":format!("vfr_{}", "a".repeat(64)),"peer":peer,
    });
    Setup {
        fixture: f,
        invite,
        account,
        peer,
        state: identity.state.unwrap(),
        request,
    }
}

#[tokio::test]
async fn setup_persists_mls_and_returns_identical_acknowledgement_only_for_identical_request() {
    let s = setup().await;
    let packet = s.packet();
    let response = s.fixture.hub.accept_setup(s.id(), &packet).await.unwrap();
    assert_eq!(
        s.fixture.hub.accept_setup(s.id(), &packet).await.unwrap(),
        response
    );
    assert!(s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .is_err());
    let reply = s.reply(&response);
    assert_eq!(reply["version"], 1);
    assert_eq!(reply["origin"], ORIGIN);
    assert_eq!(reply["registration"], s.request["registration"]);
    let binding: Binding = serde_json::from_value(reply["binding"].clone()).unwrap();
    assert_eq!(binding.device, s.fixture.device);
    assert_eq!(binding.family, s.fixture.family);
    let grant = reply["token"].as_str().unwrap();
    assert!(grant.starts_with("vrp_"));
    let joined = execute_state(
        &s.account,
        json!({
            "action":"join","roomId":binding.channel,"generation":1,
            "roster":[reply["peer"],s.peer],"welcome":reply["welcome"],
        }),
        Some(&s.state),
        (now() / 1000) as u64,
    )
    .unwrap();
    let envelope = json!({"version":1,"binding":binding,"id":Uuid::new_v4(),"expires_at":now()+30_000,
        "payload":{"token":grant,"command":{"action":"list","family":binding.family}}});
    let encrypted=execute_state(&s.account,json!({"action":"encrypt","roomId":binding.channel,"generation":1,"plaintext":envelope.to_string()}),joined.state.as_deref(),(now()/1000) as u64).unwrap();
    let ciphertext = STANDARD
        .decode(encrypted.output["ciphertext"].as_str().unwrap())
        .unwrap();
    let reopened = Hub::new(
        Store::open(&s.fixture.dir.path().join("home.db"), &[7; 32]).unwrap(),
        s.fixture.provider.clone(),
    )
    .with_license_authority(crate::domain::license::testing::authority())
    .with_relay(ORIGIN.into())
    .unwrap();
    assert_eq!(
        reopened.accept_setup(s.id(), &packet).await.unwrap(),
        response
    );
    let (parent, opened) = reopened
        .open_remote(binding.channel, &ciphertext)
        .await
        .unwrap();
    let (output, _) = crate::relay::dispatch::execute(
        &reopened,
        parent,
        &binding,
        serde_json::from_value(opened.payload).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(output.settings.len(), 1);
    assert_eq!(output.settings[0].device, s.fixture.device);
    assert!(reopened
        .open_remote(binding.channel, &ciphertext)
        .await
        .is_err());
}

#[tokio::test]
async fn setup_rejects_wrong_secret_direction_device_origin_and_unmuted_device() {
    let mut s = setup().await;
    let plain = serde_json::to_vec(&s.request).unwrap();
    let wrong = Invite::generate(&s.fixture.device.to_string(), now()).unwrap();
    assert!(s
        .fixture
        .hub
        .accept_setup(s.id(), &wrong.seal("request", &plain, now()).unwrap())
        .await
        .is_err());
    assert!(s
        .fixture
        .hub
        .accept_setup(s.id(), &s.invite.seal("response", &plain, now()).unwrap())
        .await
        .is_err());
    let mut other_device = Invite::parse(&s.invite.code().unwrap(), now()).unwrap();
    other_device.device = Uuid::new_v4().to_string();
    assert!(s
        .fixture
        .hub
        .accept_setup(
            s.id(),
            &other_device.seal("request", &plain, now()).unwrap()
        )
        .await
        .is_err());
    assert!(s
        .fixture
        .hub
        .accept_setup(Uuid::new_v4(), &s.packet())
        .await
        .is_err());
    s.request["origin"] = json!("https://unapproved.example");
    assert!(s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .is_err());
    s.request["origin"] = json!(ORIGIN);
    s.fixture
        .hub
        .parent(
            &s.fixture.parent,
            ParentCommand::Configure {
                device: s.fixture.device,
                wake_word: "hey buddy".into(),
                muted: false,
            },
        )
        .await
        .unwrap();
    assert!(s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .is_err());
    let store = Store::open(&s.fixture.dir.path().join("home.db"), &[7; 32]).unwrap();
    let grants: i64 = store
        .db
        .query_row("SELECT count(*) FROM endpoint_grants", [], |row| row.get(0))
        .unwrap();
    assert_eq!(grants, 0);
}

#[tokio::test]
async fn endpoint_grant_survives_phone_expiry_but_is_device_scoped_and_revocable() {
    let s = setup().await;
    let response = s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .unwrap();
    let reply = s.reply(&response);
    let grant = reply["token"].as_str().unwrap();
    let mut store = Store::open(&s.fixture.dir.path().join("home.db"), &[7; 32]).unwrap();
    let other = Uuid::new_v4();
    store
        .db
        .execute(
            "INSERT INTO devices(id,family,token_hash) VALUES(?1,?2,?3)",
            params![
                other.to_string(),
                s.fixture.family.to_string(),
                Uuid::new_v4().to_string()
            ],
        )
        .unwrap();
    store
        .db
        .execute(
            "UPDATE phones SET expires=?1",
            [now() - 13 * 60 * 60 * 1000],
        )
        .unwrap();
    assert!(s
        .fixture
        .hub
        .parent(
            &s.fixture.parent,
            ParentCommand::List {
                family: s.fixture.family
            }
        )
        .await
        .is_err());
    let output = s
        .fixture
        .hub
        .parent(
            grant,
            ParentCommand::List {
                family: s.fixture.family,
            },
        )
        .await
        .unwrap();
    assert_eq!(output.settings.len(), 1);
    assert_eq!(output.settings[0].device, s.fixture.device);
    assert!(s
        .fixture
        .hub
        .parent(
            grant,
            ParentCommand::Configure {
                device: other,
                wake_word: "hey buddy".into(),
                muted: false
            }
        )
        .await
        .is_err());
    s.fixture
        .hub
        .parent(
            grant,
            ParentCommand::Configure {
                device: s.fixture.device,
                wake_word: "hey buddy".into(),
                muted: false,
            },
        )
        .await
        .unwrap();
    let turn = submit(&s.fixture).await;
    assert_eq!(s.fixture.hub.remote_channels().await.unwrap().len(), 1);
    store.revoke_phones().unwrap();
    assert!(s
        .fixture
        .hub
        .parent(
            grant,
            ParentCommand::List {
                family: s.fixture.family
            }
        )
        .await
        .is_err());
    assert!(s.fixture.hub.remote_channels().await.unwrap().is_empty());
    let body: Option<String> = store
        .db
        .query_row(
            "SELECT body FROM turns WHERE id=?1",
            [turn.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(body.is_none());
    assert!(s
        .fixture
        .hub
        .device(&s.fixture.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .is_none());
}

#[tokio::test]
async fn administrative_revocation_reclaims_endpoint_enrollment_capacity() {
    let mut s = setup().await;
    let mut store = Store::open(&s.fixture.dir.path().join("home.db"), &[7; 32]).unwrap();
    for _ in 0..8 {
        s.invite = Invite::parse(&store.relay_code().unwrap(), now()).unwrap();
        s.request["channel"] = json!(Uuid::new_v4());
        s.fixture
            .hub
            .accept_setup(s.id(), &s.packet())
            .await
            .unwrap();
    }
    assert_eq!(s.fixture.hub.remote_channels().await.unwrap().len(), 8);
    store.revoke_phones().unwrap();
    assert!(s.fixture.hub.remote_channels().await.unwrap().is_empty());
    s.invite = Invite::parse(&store.relay_code().unwrap(), now()).unwrap();
    s.request["channel"] = json!(Uuid::new_v4());
    assert!(
        s.fixture
            .hub
            .accept_setup(s.id(), &s.packet())
            .await
            .is_ok(),
        "Administrative reset must allow fresh enrollment after all prior grants are revoked"
    );
}

#[tokio::test]
async fn durable_endpoint_tokens_cannot_bypass_cloud_revocation_through_local_grpc() {
    use crate::grpc as wire;
    use axum::{body::Body, http::Request};
    use prost::Message;
    use tower::ServiceExt;
    let s = setup().await;
    let response = s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .unwrap();
    let reply = s.reply(&response);
    let grant = reply["token"].as_str().unwrap();
    s.fixture
        .hub
        .parent(
            grant,
            ParentCommand::Configure {
                device: s.fixture.device,
                wake_word: "hey buddy".into(),
                muted: false,
            },
        )
        .await
        .unwrap();
    let commands = [
        (
            "EnableRemote",
            wire::EnableRemoteRequest::default().encode_to_vec(),
        ),
        (
            "DisableRemote",
            wire::DisableRemoteRequest::default().encode_to_vec(),
        ),
        (
            "ParentCommand",
            wire::ParentCommandRequest {
                command: Some(wire::parent_command_request::Command::List(
                    wire::ListDevices {
                        family: s.fixture.family.to_string(),
                    },
                )),
            }
            .encode_to_vec(),
        ),
        (
            "WatchParent",
            wire::WatchParentRequest {
                family: s.fixture.family.to_string(),
            }
            .encode_to_vec(),
        ),
        (
            "OpenTalk",
            wire::OpenTalkRequest {
                device: s.fixture.device.to_string(),
                offer: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n".into(),
                ..Default::default()
            }
            .encode_to_vec(),
        ),
    ];
    for (method, payload) in commands {
        let mut framed = vec![0];
        framed.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        framed.extend_from_slice(&payload);
        let response = crate::api::router(s.fixture.hub.clone(), None)
            .oneshot(
                Request::builder()
                    .version(axum::http::Version::HTTP_2)
                    .method("POST")
                    .uri(format!(
                        "/rpc/vulture.fambuddy.v1.FamBuddyGatewayService/{method}"
                    ))
                    .header("content-type", "application/grpc")
                    .header("authorization", format!("Bearer {grant}"))
                    .body(Body::from(framed))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            matches!(
                response
                    .headers()
                    .get("grpc-status")
                    .and_then(|v| v.to_str().ok()),
                Some("7" | "16")
            ),
            "{method} must require a local phone pairing, not accept a durable relay-only grant"
        );
    }
}

#[tokio::test]
async fn authoritative_revocation_releases_abandoned_authority_and_capacity() {
    let mut s = setup().await;
    let mut store = Store::open(&s.fixture.dir.path().join("home.db"), &[7; 32]).unwrap();
    let mut tokens = Vec::new();
    for _ in 0..8 {
        s.invite = Invite::parse(&store.relay_code().unwrap(), now()).unwrap();
        s.request["channel"] = json!(Uuid::new_v4());
        let response = s
            .fixture
            .hub
            .accept_setup(s.id(), &s.packet())
            .await
            .unwrap();
        tokens.push(s.reply(&response)["token"].as_str().unwrap().to_owned());
    }
    store
        .db
        .execute("UPDATE setup_invitations SET expires=0", [])
        .unwrap();
    assert!(s.fixture.hub.setup_invitations().await.unwrap().is_empty());
    // Expiry alone cannot distinguish abandonment from a lost confirmation.
    let channels = s.fixture.hub.remote_channels().await.unwrap();
    assert_eq!(channels.len(), 8);
    for channel in channels {
        s.fixture
            .hub
            .resolve_setup(channel.session.binding.channel, false)
            .await
            .unwrap();
    }
    assert!(s.fixture.hub.remote_channels().await.unwrap().is_empty());
    for token in tokens {
        assert!(s
            .fixture
            .hub
            .parent(
                &token,
                ParentCommand::List {
                    family: s.fixture.family
                }
            )
            .await
            .is_err());
    }
    s.invite = Invite::parse(&store.relay_code().unwrap(), now()).unwrap();
    s.request["channel"] = json!(Uuid::new_v4());
    assert!(s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .is_ok());
}

#[tokio::test]
async fn confirmed_enrollment_survives_pruning_and_removes_bootstrap_secret() {
    let s = setup().await;
    let response = s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .unwrap();
    let reply = s.reply(&response);
    s.fixture.hub.confirm_setup(s.id()).await.unwrap();
    let store = Store::open(&s.fixture.dir.path().join("home.db"), &[7; 32]).unwrap();
    let count: i64 = store
        .db
        .query_row("SELECT count(*) FROM setup_invitations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, 0);
    assert!(s.fixture.hub.setup_invitations().await.unwrap().is_empty());
    assert_eq!(s.fixture.hub.remote_channels().await.unwrap().len(), 1);
    assert!(s
        .fixture
        .hub
        .parent(
            reply["token"].as_str().unwrap(),
            ParentCommand::List {
                family: s.fixture.family
            }
        )
        .await
        .is_ok());
    assert!(s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .is_err());
}

#[tokio::test]
async fn lost_confirmation_recovers_after_expiry_then_cloud_revocation_removes_grant() {
    let s = setup().await;
    let response = s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .unwrap();
    let reply = s.reply(&response);
    let channel = Uuid::parse_str(reply["binding"]["channel"].as_str().unwrap()).unwrap();
    let store = Store::open(&s.fixture.dir.path().join("home.db"), &[7; 32]).unwrap();
    store
        .db
        .execute("UPDATE setup_invitations SET expires=0", [])
        .unwrap();
    assert!(s.fixture.hub.setup_invitations().await.unwrap().is_empty());
    assert_eq!(s.fixture.hub.remote_channels().await.unwrap().len(), 1);
    // Authenticated channel confirmation remains usable after bootstrap expiry.
    s.fixture.hub.resolve_setup(channel, true).await.unwrap();
    s.fixture.hub.resolve_setup(channel, true).await.unwrap();
    let count: i64 = store
        .db
        .query_row("SELECT count(*) FROM setup_invitations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
    assert!(s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .is_err());
    assert!(s
        .fixture
        .hub
        .parent(
            reply["token"].as_str().unwrap(),
            ParentCommand::List {
                family: s.fixture.family
            }
        )
        .await
        .is_ok());
    s.fixture.hub.resolve_setup(channel, false).await.unwrap();
    assert!(s.fixture.hub.remote_channels().await.unwrap().is_empty());
    assert!(s
        .fixture
        .hub
        .parent(
            reply["token"].as_str().unwrap(),
            ParentCommand::List {
                family: s.fixture.family
            }
        )
        .await
        .is_err());
}

#[tokio::test]
async fn cloud_revocation_stops_active_live_view_immediately() {
    let s = setup().await;
    let response = s
        .fixture
        .hub
        .accept_setup(s.id(), &s.packet())
        .await
        .unwrap();
    let reply = s.reply(&response);
    let token = reply["token"].as_str().unwrap();
    let channel = Uuid::parse_str(reply["binding"]["channel"].as_str().unwrap()).unwrap();
    s.fixture.hub.resolve_setup(channel, true).await.unwrap();
    s.fixture
        .hub
        .parent(
            token,
            ParentCommand::Configure {
                device: s.fixture.device,
                wake_word: "hey buddy".into(),
                muted: false,
            },
        )
        .await
        .unwrap();
    s.fixture
        .hub
        .parent(
            token,
            ParentCommand::ConfigureCamera {
                device: s.fixture.device,
                enabled: true,
            },
        )
        .await
        .unwrap();
    let session = s
        .fixture
        .hub
        .open_media(
            token,
            s.fixture.device,
            "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n".into(),
            crate::application::media::MediaOptions {
                video: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let before = s
        .fixture
        .hub
        .device(&s.fixture.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(before.talk, Some(session));
    assert!(before.talk_offer.unwrap().video);
    s.fixture.hub.resolve_setup(channel, false).await.unwrap();
    let after = s
        .fixture
        .hub
        .device(&s.fixture.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert!(after.talk.is_none());
    assert!(after.talk_offer.is_none());
    assert!(s
        .fixture
        .hub
        .peek_media_answer(token, s.fixture.device, session)
        .await
        .is_err());
}
