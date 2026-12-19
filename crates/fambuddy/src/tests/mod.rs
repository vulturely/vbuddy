use crate::{
    api as web,
    application::{self as hub, contracts::*, provider::Provider},
    domain::{policy::Stage, AiConfig, Error},
    providers as provider, storage as store,
};
use async_trait::async_trait;
use rusqlite::params;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use uuid::Uuid;
/// A parent using the app must not be signed out on a schedule: the window is an
/// idle timeout, and every command restarts it. Before this, the session
/// lapsed at a fixed time, the app deleted it, and the FamBuddy disappeared from
/// the family's device list with no explanation.
#[tokio::test]
async fn a_parent_command_renews_the_apps_idle_timeout() {
    use crate::{application::repository::Repository, domain::session};
    let f = fixture().await;
    // A second handle on the same encrypted database, to read what the hub wrote.
    let mut side = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    // An eighth of the window left, as it would be after weeks away from home.
    let nearly_up = now + session::LIFETIME_MS / 8;
    {
        let tx = side.begin().unwrap();
        let parent = tx.parent(&f.parent).unwrap();
        tx.renew_parent(parent.id, nearly_up).unwrap();
        tx.commit().unwrap();
    }

    f.hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap();

    let tx = side.begin().unwrap();
    let renewed = tx.parent(&f.parent).unwrap().expires.unwrap();
    tx.commit().unwrap();
    assert!(
        renewed > nearly_up,
        "the idle timeout should have moved out from {nearly_up} but is {renewed}"
    );
    assert!(
        renewed >= now + session::LIFETIME_MS - 60_000,
        "a renewed session should hold a full window, got {renewed}"
    );
}

/// A parent whose phone is lost ends that one session from another phone. Revoking every
/// phone was the only remedy before this, which signed the whole family out and took
/// away-from-home access with it.
#[tokio::test]
async fn a_parent_revokes_one_phone_and_the_rest_stay_signed_in() {
    let f = fixture().await;

    let listed = f
        .hub
        .parent(&f.parent, ParentCommand::ListPhones {})
        .await
        .unwrap();
    assert_eq!(
        listed.phones.len(),
        2,
        "both paired phones should be listed"
    );
    let mine = listed
        .phones
        .iter()
        .filter(|phone| phone.current)
        .collect::<Vec<_>>();
    assert_eq!(mine.len(), 1, "exactly one session is the caller's own");
    let lost = listed
        .phones
        .iter()
        .find(|phone| !phone.current)
        .expect("the other phone should be listed");
    assert!(
        lost.paired.is_some() && lost.seen.is_some(),
        "a phone paired by this hub should carry both moments"
    );

    f.hub
        .parent(&f.parent, ParentCommand::RevokePhone { phone: lost.id })
        .await
        .unwrap();

    // The revoked phone has lost its authority, and says so the same way any
    // unpaired caller does.
    assert!(matches!(
        f.hub
            .parent(&f.other_parent, ParentCommand::List { family: f.family })
            .await,
        Err(Error::Forbidden)
    ));

    // The phone that did the revoking is untouched, and now the only one listed.
    let left = f
        .hub
        .parent(&f.parent, ParentCommand::ListPhones {})
        .await
        .unwrap();
    assert_eq!(left.phones.len(), 1);
    assert!(left.phones[0].current);
}

/// A phone cannot be revoked out of another household: the family comes from the
/// caller's own token, never from the request.
#[tokio::test]
async fn a_revoke_cannot_reach_another_familys_phone() {
    let f = fixture().await;
    // Another household's session, in this same database, so that the family is the
    // only thing standing between the caller and it.
    let outsider = Uuid::new_v4();
    {
        let store = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
        store
            .db
            .execute(
                "INSERT INTO phones(id,family,token_hash,expires,paired,seen)
                 VALUES(?1,?2,?3,?4,?5,?5)",
                params![
                    outsider.to_string(),
                    Uuid::new_v4().to_string(),
                    format!("outsider:{outsider}"),
                    chrono::Utc::now().timestamp_millis() + crate::domain::session::LIFETIME_MS,
                    chrono::Utc::now().timestamp_millis()
                ],
            )
            .unwrap();
    }

    assert!(matches!(
        f.hub
            .parent(&f.parent, ParentCommand::RevokePhone { phone: outsider })
            .await,
        Err(Error::Invalid)
    ));

    // And this family is still whole.
    let listed = f
        .hub
        .parent(&f.parent, ParentCommand::ListPhones {})
        .await
        .unwrap();
    assert_eq!(listed.phones.len(), 2);
}

struct Fake(AtomicUsize);
#[async_trait]
impl Provider for Fake {
    fn destination(&self, config: &AiConfig) -> Result<String, Error> {
        provider::destination(config)
    }
    async fn answer(
        &self,
        _: AiConfig,
        question: crate::application::provider::ApprovedQuestion<'_>,
    ) -> Result<String, Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        assert_eq!(question.text, "Why is the sky blue?");
        Ok("Sunlight scatters in the air.".into())
    }
}
struct Fixture {
    hub: hub::Hub,
    family: Uuid,
    device: Uuid,
    /// A parent's enrolled voice ("Dad"): questions follow the AI mode.
    speaker: Uuid,
    /// An unlabelled enrolled voice, which counts as a child's.
    child: Uuid,
    token: String,
    parent: String,
    other_parent: String,
    provider: Arc<Fake>,
    dir: tempfile::TempDir,
}
async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store::Store::open(&dir.path().join("home.db"), &[7; 32]).unwrap();
    let (family, device, token) = store.initialize().unwrap();
    let speaker = store.enroll(device, vec![vec![1.0; 128]; 3]).unwrap();
    let child = store.enroll(device, vec![vec![-1.0; 128]; 3]).unwrap();
    let code = store.phone_code().unwrap();
    let parent = store.pair_phone(&code).unwrap().token;
    let code = store.phone_code().unwrap();
    let other_parent = store.pair_phone(&code).unwrap().token;
    let provider = Arc::new(Fake(AtomicUsize::new(0)));
    let hub = hub::Hub::new(store, provider.clone())
        .with_license_authority(crate::domain::license::testing::authority());
    hub.parent(
        &parent,
        ParentCommand::Configure {
            device,
            wake_word: "hey buddy".into(),
            muted: false,
        },
    )
    .await
    .unwrap();
    hub.parent(
        &parent,
        ParentCommand::SaveProvider {
            device,
            config: AiConfig {
                provider: "openai".into(),
                model: "fixture".into(),
                endpoint: String::new(),
                api_key: "test-key-not-a-real-secret".into(),
                max_microusd_per_token: 1,
                ..Default::default()
            },
        },
    )
    .await
    .unwrap();
    // Questions asked aloud come from a parent unless a test uses the child's voice.
    hub.parent(
        &parent,
        ParentCommand::LabelVoice {
            device,
            speaker,
            name: "Dad".into(),
            role: crate::domain::asker::AskerRole::Parent,
        },
    )
    .await
    .unwrap();
    // The household is licensed for every paid feature; licensing tests change that.
    hub.parent(
        &parent,
        ParentCommand::InstallLicense {
            device,
            token: crate::domain::license::testing::token(&[
                crate::domain::license::ON_DEVICE_AI,
                crate::domain::license::REMOTE_ACCESS,
                crate::domain::license::SERVER_ALERTS,
                crate::domain::license::LIVE_CAMERA,
            ]),
        },
    )
    .await
    .unwrap();
    Fixture {
        hub,
        family,
        device,
        speaker,
        child,
        token,
        parent,
        other_parent,
        provider,
        dir,
    }
}
async fn submit(f: &Fixture) -> Uuid {
    submit_as(f, f.speaker).await
}
/// A question asked aloud by this enrolled voice.
async fn submit_as(f: &Fixture, speaker: Uuid) -> Uuid {
    let turn = Uuid::new_v4();
    f.hub
        .device(
            &f.token,
            DeviceCommand::Submit {
                speaker,
                turn,
                session: Uuid::new_v4(),
                text: "Why is the sky blue?".into(),
            },
        )
        .await
        .unwrap();
    turn
}
async fn review(f: &Fixture) -> View {
    f.hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap()
        .turns
        .remove(0)
}
async fn approve(f: &Fixture, id: Uuid) {
    let review = review(f).await.review.unwrap();
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Approve {
                device: f.device,
                turn: id,
                review,
            },
        )
        .await
        .unwrap();
}

async fn answer(f: &Fixture, turn: Uuid, text: &str) -> Result<Output, Error> {
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Answer {
                device: f.device,
                turn,
                text: text.into(),
            },
        )
        .await
}

#[tokio::test]
async fn parent_device_ai_waits_for_the_approving_app_and_still_needs_answer_review() {
    let f = fixture().await;
    f.hub
        .parent(
            &f.parent,
            ParentCommand::SaveProvider {
                device: f.device,
                config: AiConfig {
                    provider: crate::domain::PARENT_DEVICE.into(),
                    ..Default::default()
                },
            },
        )
        .await
        .unwrap();
    let id = submit(&f).await;
    // Answers cannot skip the parent's question approval.
    assert!(answer(&f, id, "Too early.").await.is_err());
    approve(&f, id).await;
    // The device never dispatches: no key, no provider call.
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
    let waiting = review(&f).await;
    assert_eq!(waiting.stage, Stage::AwaitingAnswer);
    // The approving app can read the question again, for example after a restart.
    assert_eq!(waiting.text, "Why is the sky blue?");
    // Another parent cannot answer a question they did not approve.
    assert!(matches!(
        f.hub
            .parent(
                &f.other_parent,
                ParentCommand::Answer {
                    device: f.device,
                    turn: id,
                    text: "Not mine to answer.".into(),
                },
            )
            .await,
        Err(Error::Forbidden)
    ));
    assert!(answer(&f, id, "").await.is_err());
    answer(&f, id, "Sunlight scatters in the air.")
        .await
        .unwrap();
    let pending = review(&f).await;
    assert_eq!(pending.stage, Stage::AnswerPending);
    assert!(answer(&f, id, "A second answer.").await.is_err());
    assert!(f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .is_none());
    // The parent still reviews the answer before it is spoken.
    approve(&f, id).await;
    assert_eq!(
        f.hub
            .device(&f.token, DeviceCommand::Poll {})
            .await
            .unwrap()
            .playback
            .unwrap()
            .text,
        "Sunlight scatters in the air."
    );
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn devices_with_their_own_provider_refuse_parent_supplied_answers() {
    let f = fixture().await;
    let id = submit(&f).await;
    approve(&f, id).await;
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 1);
    assert_eq!(review(&f).await.stage, Stage::AnswerPending);
    assert!(matches!(
        answer(&f, id, "Injected answer.").await,
        Err(Error::Forbidden)
    ));
}

#[tokio::test]
async fn provider_and_playback_each_require_exact_separate_approval() {
    let f = fixture().await;
    let id = submit(&f).await;
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
    assert!(f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .is_none());
    approve(&f, id).await;
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 1);
    assert!(f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .is_none());
    assert_eq!(review(&f).await.stage, Stage::AnswerPending);
    approve(&f, id).await;
    assert_eq!(
        f.hub
            .device(&f.token, DeviceCommand::Poll {})
            .await
            .unwrap()
            .playback
            .unwrap()
            .text,
        "Sunlight scatters in the air."
    );
    assert!(f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .is_none());
    f.hub
        .device(&f.token, DeviceCommand::Complete { turn: id })
        .await
        .unwrap();
    assert!(
        !f.hub
            .device(&f.token, DeviceCommand::PlaybackStatus { turn: id })
            .await
            .unwrap()
            .playback_allowed
    );
}
#[tokio::test]
async fn restart_keeps_consumed_claims_and_rejects_reused_turn_ids() {
    let f = fixture().await;
    let id = submit(&f).await;
    approve(&f, id).await;
    approve(&f, id).await;
    f.hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    let reopened = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let hub = hub::Hub::new(reopened, f.provider.clone());
    assert!(hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .is_none());
    assert!(hub
        .device(
            &f.token,
            DeviceCommand::Submit {
                speaker: f.speaker,
                turn: id,
                session: Uuid::new_v4(),
                text: "Replay".into()
            }
        )
        .await
        .is_err());
}
#[tokio::test]
async fn concurrent_approval_dispatches_once_and_edit_invalidates_receipt() {
    let f = fixture().await;
    let id = submit(&f).await;
    let stale = review(&f).await.review.unwrap();
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Edit {
                device: f.device,
                turn: id,
                text: "Edited".into(),
            },
        )
        .await
        .unwrap();
    assert!(f
        .hub
        .parent(
            &f.parent,
            ParentCommand::Approve {
                device: f.device,
                turn: id,
                review: stale
            }
        )
        .await
        .is_err());
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Edit {
                device: f.device,
                turn: id,
                text: "Why is the sky blue?".into(),
            },
        )
        .await
        .unwrap();
    let review = review(&f).await.review.unwrap();
    let (a, b) = tokio::join!(
        f.hub.parent(
            &f.parent,
            ParentCommand::Approve {
                device: f.device,
                turn: id,
                review: review.clone()
            }
        ),
        f.hub.parent(
            &f.parent,
            ParentCommand::Approve {
                device: f.device,
                turn: id,
                review
            }
        )
    );
    assert_ne!(a.is_ok(), b.is_ok());
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn cross_family_device_credentials_and_expired_approvals_are_denied() {
    let f = fixture().await;
    let id = submit(&f).await;
    let review = review(&f).await.review.unwrap();
    assert!(f
        .hub
        .parent(&f.token, ParentCommand::List { family: f.family })
        .await
        .is_err());
    assert!(f
        .hub
        .device(&f.parent, DeviceCommand::Poll {})
        .await
        .is_err());
    assert!(f
        .hub
        .parent(
            &f.parent,
            ParentCommand::List {
                family: Uuid::new_v4()
            }
        )
        .await
        .is_err());
    let other = Uuid::new_v4();
    {
        let store = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
        store
            .db
            .execute(
                "INSERT INTO devices(id,family,token_hash) VALUES(?1,?2,?3)",
                params![
                    other.to_string(),
                    Uuid::new_v4().to_string(),
                    store::hash(&store::secret("vrd_"), "vrd_").unwrap()
                ],
            )
            .unwrap();
        store
            .db
            .execute(
                "UPDATE turns SET expires=0 WHERE id=?1",
                params![id.to_string()],
            )
            .unwrap();
    }
    assert!(f
        .hub
        .parent(
            &f.parent,
            ParentCommand::Configure {
                device: other,
                wake_word: "hello".into(),
                muted: false
            }
        )
        .await
        .is_err());
    assert!(f
        .hub
        .parent(
            &f.parent,
            ParentCommand::Approve {
                device: f.device,
                turn: id,
                review
            }
        )
        .await
        .is_err());
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn mute_cancel_and_phone_revocation_stop_claimed_audio() {
    let f = fixture().await;
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Announce {
                device: f.device,
                text: "Dinner is ready.".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
    let playback = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .unwrap();
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Cancel {
                device: f.device,
                turn: playback.turn,
            },
        )
        .await
        .unwrap();
    assert!(
        !f.hub
            .device(
                &f.token,
                DeviceCommand::PlaybackStatus {
                    turn: playback.turn
                }
            )
            .await
            .unwrap()
            .playback_allowed
    );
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
    assert!(f
        .hub
        .device(
            &f.token,
            DeviceCommand::Submit {
                speaker: f.speaker,
                turn: Uuid::new_v4(),
                session: Uuid::new_v4(),
                text: "Muted".into()
            }
        )
        .await
        .is_err());
    f.hub
        .parent(&f.parent, ParentCommand::Logout {})
        .await
        .unwrap();
    assert!(f
        .hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .is_err());
}
#[tokio::test]
async fn sqlcipher_encrypts_database_and_wal_and_rejects_wrong_keys() {
    let f = fixture().await;
    submit(&f).await;
    for path in [
        f.dir.path().join("home.db"),
        f.dir.path().join("home.db-wal"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            for secret in [
                b"SQLite format 3".as_slice(),
                b"Why is the sky blue?",
                b"test-key-not-a-real-secret",
            ] {
                assert!(!bytes.windows(secret.len()).any(|v| v == secret));
            }
        }
    }
    assert!(store::Store::open(&f.dir.path().join("home.db"), &[8; 32]).is_err());
}
#[tokio::test]
async fn pairing_is_one_use_and_live_talk_requires_active_parent_lease() {
    let f = fixture().await;
    let code = store::Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .phone_code()
        .unwrap();
    f.hub.pair_phone(&code).await.unwrap();
    assert!(f.hub.pair_phone(&code).await.is_err());
    assert!(f
        .hub
        .device(
            &f.token,
            DeviceCommand::Talk {
                session: Uuid::new_v4(),
                pcm: None
            }
        )
        .await
        .is_err());
    let talk = f
        .hub
        .parent(&f.parent, ParentCommand::StartTalk { device: f.device })
        .await
        .unwrap()
        .talk
        .unwrap();
    assert_eq!(
        f.hub
            .device(&f.token, DeviceCommand::Poll {})
            .await
            .unwrap()
            .talk,
        Some(talk)
    );
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Talk {
                device: f.device,
                session: talk,
                pcm: Some("AAAAAA==".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        f.hub
            .device(
                &f.token,
                DeviceCommand::Talk {
                    session: talk,
                    pcm: None
                }
            )
            .await
            .unwrap()
            .audio,
        vec!["AAAAAA=="]
    );
    store::Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .db
        .execute("UPDATE talks SET expires=0", [])
        .unwrap();
    assert!(f
        .hub
        .device(
            &f.token,
            DeviceCommand::Talk {
                session: talk,
                pcm: None
            }
        )
        .await
        .is_err());
}
#[tokio::test]
async fn invalid_wire_fields_and_unauthenticated_requests_never_reach_provider() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let f = fixture().await;
    let app = web::router(f.hub.clone(), None);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/vulture.fambuddy.v1.FamBuddyGatewayService/ParentCommand")
                .header("content-type", "application/grpc-web+proto")
                .body(Body::from(vec![0_u8; 5]))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()["grpc-status"], "16");
    assert_eq!(response.headers()["cache-control"], "no-store");
    let removed = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/fambuddy/parent")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(removed.headers()["grpc-status"], "12");
    assert!(serde_json::from_str::<DeviceCommand>(
        "{\"action\":\"poll\",\"raw_audio\":\"unexpected\"}"
    )
    .is_err());
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
}

mod transport;

#[tokio::test]
async fn admin_revocation_invalidates_unused_pairing_codes_and_active_sessions() {
    let f = fixture().await;
    let turn = submit(&f).await;
    let mut store = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let stale_code = store.phone_code().unwrap();
    store.revoke_phones().unwrap();
    assert!(f.hub.pair_phone(&stale_code).await.is_err());
    assert!(f
        .hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .is_err());
    let body: Option<String> = store
        .db
        .query_row(
            "SELECT body FROM turns WHERE id=?1",
            [turn.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert!(body.is_none());
    let fresh_code = store.phone_code().unwrap();
    f.hub.pair_phone(&fresh_code).await.unwrap();
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn admin_revocation_rolls_back_all_changes_on_storage_failure() {
    let f = fixture().await;
    submit(&f).await;
    let mut store = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let code = store.phone_code().unwrap();
    store
        .db
        .execute_batch(
            "CREATE TRIGGER reject_cancellation BEFORE UPDATE ON turns
         BEGIN SELECT RAISE(ABORT, 'injected storage failure'); END;",
        )
        .unwrap();
    assert!(store.revoke_phones().is_err());
    store
        .db
        .execute_batch("DROP TRIGGER reject_cancellation")
        .unwrap();
    f.hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    f.hub.pair_phone(&code).await.unwrap();
    assert_eq!(review(&f).await.stage, Stage::QuestionPending);
}

#[tokio::test]
async fn pushed_playback_authority_is_single_claim_and_revokes_on_mute() {
    let f = fixture().await;
    let id = submit(&f).await;
    approve(&f, id).await;
    approve(&f, id).await;
    let first = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(first.authorized_playback, Some(id));
    assert!(first.playback.is_some());
    let next = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(next.authorized_playback, Some(id));
    assert!(next.playback.is_none());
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
    let muted = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert!(muted.authorized_playback.is_none());
    assert!(muted.playback.is_none());
}

#[cfg(feature = "remote-relay")]
pub(crate) mod remote;

mod approvals;
mod buddies;
mod captions;
mod certificate;
mod conversation;
mod enrollment;
mod homework;
mod licensing;
mod local_ai;
mod media;
#[cfg(feature = "remote-relay")]
mod notices;
#[cfg(feature = "remote-relay")]
mod onboarding;
mod pairing;
mod screen_pin;
mod updates;

#[cfg(feature = "remote-relay")]
#[tokio::test]
async fn only_the_held_answer_or_a_fixed_cue_may_use_the_family_voice() {
    use crate::application::services::speech::Speech;
    let f = fixture().await;
    let answer = |turn, text: &str| Speech::Answer {
        turn,
        text: text.into(),
    };
    let id = submit(&f).await;
    // Nothing is spoken for an answer this device does not hold.
    assert!(matches!(
        f.hub.speech(&f.token, answer(id, "Anything at all.")).await,
        Err(Error::Forbidden)
    ));
    approve(&f, id).await;
    approve(&f, id).await;
    f.hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .unwrap();
    let cleared = f
        .hub
        .speech(&f.token, answer(id, "Sunlight scatters in the air."))
        .await
        .unwrap();
    assert_eq!(cleared.text, "Sunlight scatters in the air.");
    // Without remote access there is no channel to ask, so the device uses its own voice.
    assert!(cleared.channels.is_empty());
    assert!(matches!(
        f.hub.speech(&f.token, answer(id, "  ")).await,
        Err(Error::Invalid)
    ));
    assert!(matches!(
        f.hub.speech(&f.token, answer(id, &"a".repeat(8_001))).await,
        Err(Error::Invalid)
    ));
    assert_eq!(
        f.hub.speech(&f.token, Speech::Paired).await.unwrap().text,
        "I am paired"
    );
    assert_eq!(
        f.hub
            .speech(&f.token, Speech::Listening)
            .await
            .unwrap()
            .text,
        "I am listening now"
    );
    assert!(f.hub.speech("vrd_unknown", Speech::Paired).await.is_err());
    // After playback completes, the answer can no longer be spoken.
    f.hub
        .device(&f.token, DeviceCommand::Complete { turn: id })
        .await
        .unwrap();
    assert!(matches!(
        f.hub
            .speech(&f.token, answer(id, "Sunlight scatters in the air."))
            .await,
        Err(Error::Forbidden)
    ));
    // A muted device says nothing.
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
    assert!(matches!(
        f.hub.speech(&f.token, Speech::Paired).await,
        Err(Error::Invalid)
    ));
}
