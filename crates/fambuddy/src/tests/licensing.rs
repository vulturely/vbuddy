//! FamBuddy licenses: parents install them per device, the hub reports their status and
//! paid features follow them. Everything else works without one.
use super::{fixture, Fixture};
use crate::{
    application::media::MediaOptions,
    domain::{
        license::{testing, Feature, ON_DEVICE_AI, REMOTE_ACCESS, SERVER_ALERTS},
        license::{LicenseState, LIVE_CAMERA},
        Error,
    },
    protocol::{DeviceCommand, License, Output, ParentCommand},
    storage::Store,
};

const AUDIO: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
const VIDEO: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n";

async fn install(f: &Fixture, token: &str) -> Result<Output, Error> {
    f.hub
        .parent(
            &f.parent,
            ParentCommand::InstallLicense {
                device: f.device,
                token: token.into(),
            },
        )
        .await
}
async fn license(f: &Fixture) -> License {
    f.hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap()
        .settings
        .remove(0)
        .license
}
fn stored(f: &Fixture) -> Option<String> {
    Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .db
        .query_row(
            "SELECT license FROM devices WHERE id=?1",
            [f.device.to_string()],
            |r| r.get(0),
        )
        .unwrap()
}
/// Stores a token as if time had passed since it was installed.
fn store_directly(f: &Fixture, token: &str) {
    Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .db
        .execute(
            "UPDATE devices SET license=?2 WHERE id=?1",
            [f.device.to_string(), token.to_owned()],
        )
        .unwrap();
}
async fn camera(f: &Fixture, enabled: bool) -> Result<Output, Error> {
    f.hub
        .parent(
            &f.parent,
            ParentCommand::ConfigureCamera {
                device: f.device,
                enabled,
            },
        )
        .await
}
fn video() -> MediaOptions {
    MediaOptions {
        video: true,
        ..Default::default()
    }
}

#[tokio::test]
async fn parents_install_and_remove_a_license_and_never_see_the_token() {
    let f = fixture().await;
    let token = testing::token(&[LIVE_CAMERA, ON_DEVICE_AI]);
    let output = install(&f, &format!("  {token}\n")).await.unwrap();
    let status = &output.settings[0].license;
    assert_eq!(status.state, LicenseState::Valid);
    assert_eq!(status.edition, "family");
    assert_eq!(status.features, [ON_DEVICE_AI, LIVE_CAMERA]);
    assert!(status.expires_at.is_some());
    assert!(!serde_json::to_string(&output).unwrap().contains(&token));
    // Stored trimmed, on the hub only.
    assert_eq!(stored(&f), Some(token.clone()));
    // Parents listing and the device itself both see the status, never the token.
    assert_eq!(license(&f).await, *status);
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(polled.settings[0].license, *status);
    assert!(!serde_json::to_string(&polled).unwrap().contains(&token));
    // An empty token removes it.
    let removed = install(&f, " ").await.unwrap();
    assert_eq!(removed.settings[0].license, License::none());
    assert_eq!(stored(&f), None);
}

#[tokio::test]
async fn invalid_or_expired_licenses_are_refused_and_never_stored() {
    let f = fixture().await;
    let before = stored(&f);
    let mut wrong = testing::claims(&[LIVE_CAMERA], None);
    wrong.aud = "report-engine".into();
    for token in ["not-a-license".to_owned(), testing::signed(&wrong)] {
        let error = install(&f, &token).await.err().unwrap();
        assert!(matches!(error, Error::InvalidLicense));
        assert!(error.to_string().contains("not a valid FamBuddy license"));
    }
    let now = chrono::Utc::now().timestamp();
    let expired = testing::signed(&testing::claims(&[LIVE_CAMERA], Some(now - 10)));
    let error = install(&f, &expired).await.err().unwrap();
    assert!(matches!(error, Error::ExpiredLicense));
    assert!(error.to_string().contains("expired"));
    assert_eq!(stored(&f), before);
    assert_eq!(license(&f).await.state, LicenseState::Valid);
    // Only the device's own family may install one.
    assert!(matches!(
        f.hub
            .parent(
                &f.token,
                ParentCommand::InstallLicense {
                    device: f.device,
                    token: testing::token(&[LIVE_CAMERA]),
                },
            )
            .await,
        Err(Error::Forbidden)
    ));
}

#[tokio::test]
async fn an_expired_license_reports_expired_and_turns_paid_features_off() {
    let f = fixture().await;
    camera(&f, true).await.unwrap();
    let now = chrono::Utc::now().timestamp();
    store_directly(
        &f,
        &testing::signed(&testing::claims(&[LIVE_CAMERA], Some(now - 5))),
    );
    let status = license(&f).await;
    assert_eq!(status.state, LicenseState::Expired);
    assert!(status.features.is_empty());
    assert_eq!(
        status.expires_at,
        chrono::DateTime::from_timestamp(now - 5, 0)
    );
    let settings = f
        .hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap()
        .settings
        .remove(0);
    assert!(!settings.camera_enabled);
    assert!(!f.hub.licensed(f.device, Feature::LiveCamera).await.unwrap());
}

#[tokio::test]
async fn free_features_work_without_any_license() {
    let f = fixture().await;
    install(&f, "").await.unwrap();
    assert_eq!(license(&f).await, License::none());
    f.hub
        .parent(
            &f.parent,
            ParentCommand::ConfigureCaptions {
                device: f.device,
                enabled: false,
            },
        )
        .await
        .unwrap();
    f.hub
        .parent(
            &f.parent,
            ParentCommand::ConfigureUpdates {
                device: f.device,
                automatic: true,
            },
        )
        .await
        .unwrap();
    camera(&f, false).await.unwrap();
    super::submit(&f).await;
    // Audio-only live talk is free.
    let session = f
        .hub
        .open_media(&f.parent, f.device, AUDIO.into(), MediaOptions::default())
        .await
        .unwrap();
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(polled.talk, Some(session));
}

#[tokio::test]
async fn live_camera_needs_the_feature_and_ends_with_the_license() {
    let f = fixture().await;
    install(&f, &testing::token(&[REMOTE_ACCESS]))
        .await
        .unwrap();
    let error = camera(&f, true).await.err().unwrap();
    assert!(matches!(error, Error::Unlicensed(Feature::LiveCamera)));
    assert_eq!(
        error.to_string(),
        "This needs a FamBuddy license with Live camera."
    );
    assert!(matches!(
        f.hub
            .open_media(&f.parent, f.device, VIDEO.into(), video())
            .await,
        Err(Error::Unlicensed(Feature::LiveCamera))
    ));
    // With the feature, the camera and a video talk work.
    install(&f, &testing::token(&[LIVE_CAMERA])).await.unwrap();
    camera(&f, true).await.unwrap();
    let session = f
        .hub
        .open_media(&f.parent, f.device, VIDEO.into(), video())
        .await
        .unwrap();
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert!(polled.settings[0].camera_enabled);
    assert_eq!(polled.talk, Some(session));
    // Removing the license ends the video talk and reads the camera as off, but keeps
    // the parent's choice for when a license is back.
    install(&f, "").await.unwrap();
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert!(!polled.settings[0].camera_enabled);
    assert_eq!(polled.talk, None);
    assert!(f
        .hub
        .peek_media_answer(&f.parent, f.device, session)
        .await
        .is_err());
    install(&f, &testing::token(&[LIVE_CAMERA])).await.unwrap();
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert!(polled.settings[0].camera_enabled);
    // Turning the camera off never needs a license.
    install(&f, "").await.unwrap();
    camera(&f, false).await.unwrap();
}

#[tokio::test]
async fn future_features_can_ask_whether_they_are_licensed() {
    let f = fixture().await;
    assert!(f.hub.licensed(f.device, Feature::OnDeviceAi).await.unwrap());
    install(&f, &testing::token(&[SERVER_ALERTS]))
        .await
        .unwrap();
    assert!(!f.hub.licensed(f.device, Feature::OnDeviceAi).await.unwrap());
    assert!(f
        .hub
        .licensed(f.device, Feature::ServerAlerts)
        .await
        .unwrap());
    assert!(matches!(
        f.hub
            .licensed(uuid::Uuid::new_v4(), Feature::OnDeviceAi)
            .await,
        Err(Error::Forbidden)
    ));
}

#[cfg(feature = "remote-relay")]
mod remote {
    use super::{install, testing, Feature, REMOTE_ACCESS, SERVER_ALERTS};
    use crate::{
        application::RemoteSetup,
        domain::Error,
        protocol::ParentCommand,
        relay::Peer,
        storage::Store,
        tests::{
            fixture, notices::enable_remote, notices::next, notices::nothing, notices::notifying,
            submit,
        },
    };
    use uuid::Uuid;

    #[tokio::test]
    async fn remote_access_needs_the_feature_and_unlicensed_channels_stop_serving() {
        let mut f = fixture().await;
        let _received = notifying(&mut f, false);
        let channel = enable_remote(&f).await;
        assert_eq!(f.hub.remote_channels().await.unwrap().len(), 1);
        install(&f, &testing::token(&[SERVER_ALERTS]))
            .await
            .unwrap();
        // Kept, but no longer served or opened.
        assert!(f.hub.remote_channels().await.unwrap().is_empty());
        assert!(matches!(
            f.hub.open_remote(channel, b"anything").await,
            Err(Error::Unlicensed(Feature::RemoteAccess))
        ));
        assert!(matches!(
            f.hub.seal_remote(channel, serde_json::json!({})).await,
            Err(Error::Unlicensed(Feature::RemoteAccess))
        ));
        let count: i64 = Store::open(&f.dir.path().join("home.db"), &[7; 32])
            .unwrap()
            .db
            .query_row("SELECT COUNT(*) FROM remote_channels", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        // New remote access is refused with a clear reason.
        let error = f
            .hub
            .enable_remote(
                &f.parent,
                RemoteSetup {
                    device: f.device,
                    channel: Uuid::new_v4(),
                    origin: "https://vulture.example".into(),
                    credential: format!("vfr_{}", "b".repeat(64)),
                    peer: Peer {
                        account_id: "paired-parent".into(),
                        device_id: "device".into(),
                        fingerprint: "fingerprint".into(),
                        key_package: "key-package".into(),
                    },
                },
            )
            .await
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            "This needs a FamBuddy license with Remote access."
        );
        // The same channel serves again once the license includes remote access.
        install(&f, &testing::token(&[REMOTE_ACCESS]))
            .await
            .unwrap();
        assert_eq!(f.hub.remote_channels().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn relay_setup_codes_and_setups_need_remote_access() {
        let f = fixture().await;
        let hub = f
            .hub
            .clone()
            .with_relay("https://vulture.example".into())
            .unwrap();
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
        assert!(hub.relay_code().await.is_ok());
        install(&f, &testing::token(&[SERVER_ALERTS]))
            .await
            .unwrap();
        assert!(matches!(
            hub.relay_code().await,
            Err(Error::Unlicensed(Feature::RemoteAccess))
        ));
    }

    #[tokio::test]
    async fn server_alerts_need_their_own_feature() {
        let mut f = fixture().await;
        let mut received = notifying(&mut f, false);
        enable_remote(&f).await;
        install(&f, &testing::token(&[REMOTE_ACCESS]))
            .await
            .unwrap();
        submit(&f).await;
        nothing(&mut received).await;
        install(&f, &testing::token(&[REMOTE_ACCESS, SERVER_ALERTS]))
            .await
            .unwrap();
        let turn = submit(&f).await;
        assert_eq!(next(&mut received).await.1.turn, turn);
    }
}
