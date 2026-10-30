//! Live captions and parent questions keep both approval gates and family scope.
use super::{answer, approve, fixture, review, submit, Fixture};
use crate::{
    domain::{policy::Stage, AiConfig, Error},
    protocol::{DeviceCommand, Output, ParentCommand},
};
use std::sync::atomic::Ordering;
use uuid::Uuid;

async fn list(f: &Fixture) -> Output {
    f.hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap()
}
async fn captions(f: &Fixture, enabled: bool) -> Output {
    f.hub
        .parent(
            &f.parent,
            ParentCommand::ConfigureCaptions {
                device: f.device,
                enabled,
            },
        )
        .await
        .unwrap()
}
async fn poll(f: &Fixture) -> Output {
    f.hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
}
async fn ask(f: &Fixture, token: &str, text: &str) -> Result<Output, Error> {
    f.hub
        .parent(
            token,
            ParentCommand::Ask {
                device: f.device,
                text: text.into(),
            },
        )
        .await
}
/// An approved answer the device has claimed and is now speaking.
async fn speaking(f: &Fixture) -> Uuid {
    let id = submit(f).await;
    approve(f, id).await;
    approve(f, id).await;
    assert!(list(f).await.captions.is_empty());
    assert_eq!(poll(f).await.playback.unwrap().turn, id);
    id
}

#[tokio::test]
async fn captions_are_on_by_default_and_only_the_family_can_switch_them() {
    let f = fixture().await;
    assert!(poll(&f).await.settings[0].captions_enabled);
    assert!(list(&f).await.settings[0].captions_enabled);
    for (token, device) in [(&f.token, f.device), (&f.parent, Uuid::new_v4())] {
        assert!(f
            .hub
            .parent(
                token,
                ParentCommand::ConfigureCaptions {
                    device,
                    enabled: false,
                },
            )
            .await
            .is_err());
    }
    let off = captions(&f, false).await;
    assert!(!off.settings[0].captions_enabled);
    assert!(!poll(&f).await.settings[0].captions_enabled);
    // Other settings keep their values when captions change, and vice versa.
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Configure {
                device: f.device,
                wake_word: "hey buddy".into(),
                muted: false,
            },
        )
        .await
        .unwrap();
    let settings = &list(&f).await.settings[0];
    assert!(!settings.captions_enabled);
    assert!(!settings.camera_enabled);
    assert!(!settings.muted);
    assert!(captions(&f, true).await.settings[0].captions_enabled);
}

#[tokio::test]
async fn claimed_playback_is_captioned_for_parents_until_completed() {
    let f = fixture().await;
    let mut changes = f.hub.subscribe();
    changes.borrow_and_update();
    let id = speaking(&f).await;
    assert!(changes.has_changed().unwrap());
    let listed = list(&f).await;
    let caption = &listed.captions[0];
    assert_eq!(listed.captions.len(), 1);
    assert_eq!(caption.device, f.device);
    assert_eq!(caption.turn, id);
    assert_eq!(caption.text, "Sunlight scatters in the air.");
    assert!(caption.started_at <= chrono::Utc::now());
    // A device's own snapshots never carry captions.
    assert!(poll(&f).await.captions.is_empty());
    // Captions off hides them without ending playback; turning them on shows them again.
    assert!(captions(&f, false).await.captions.is_empty());
    assert!(list(&f).await.captions.is_empty());
    assert_eq!(captions(&f, true).await.captions.len(), 1);
    // Completing another turn leaves this caption.
    assert!(f
        .hub
        .device(
            &f.token,
            DeviceCommand::Complete {
                turn: Uuid::new_v4()
            }
        )
        .await
        .is_err());
    assert_eq!(list(&f).await.captions.len(), 1);
    changes.borrow_and_update();
    f.hub
        .device(&f.token, DeviceCommand::Complete { turn: id })
        .await
        .unwrap();
    assert!(changes.has_changed().unwrap());
    assert!(list(&f).await.captions.is_empty());
}

#[tokio::test]
async fn mute_cancel_live_talk_and_revocation_clear_captions() {
    let f = fixture().await;
    speaking(&f).await;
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
    assert!(list(&f).await.captions.is_empty());

    let f = fixture().await;
    let id = speaking(&f).await;
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Cancel {
                device: f.device,
                turn: id,
            },
        )
        .await
        .unwrap();
    assert!(list(&f).await.captions.is_empty());

    let f = fixture().await;
    speaking(&f).await;
    f.hub
        .parent(&f.parent, ParentCommand::StartTalk { device: f.device })
        .await
        .unwrap();
    assert!(list(&f).await.captions.is_empty());

    let f = fixture().await;
    speaking(&f).await;
    f.hub
        .parent(&f.parent, ParentCommand::Revoke { device: f.device })
        .await
        .unwrap();
    assert!(list(&f).await.captions.is_empty());
}

#[tokio::test]
async fn a_parent_question_is_approved_by_asking_and_its_answer_still_needs_review() {
    let f = fixture().await;
    let mut changes = f.hub.subscribe();
    changes.borrow_and_update();
    let output = ask(&f, &f.parent, "Why is the sky blue?").await.unwrap();
    assert!(changes.has_changed().unwrap());
    // Asking dispatched the question once, without a separate question approval.
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 1);
    assert_eq!(output.turns[0].stage, Stage::AnswerPending);
    let pending = review(&f).await;
    assert_eq!(pending.stage, Stage::AnswerPending);
    assert_eq!(pending.text, "Sunlight scatters in the air.");
    assert!(pending.destination.ends_with("| fixture"));
    // The parent, not an enrolled voice, asked it.
    assert_ne!(pending.scope.speaker, f.speaker);
    let id = pending.scope.turn;
    assert!(poll(&f).await.playback.is_none());
    approve(&f, id).await;
    assert_eq!(
        poll(&f).await.playback.unwrap().text,
        "Sunlight scatters in the air."
    );
}

#[tokio::test]
async fn parent_device_ai_waits_for_the_asking_parent() {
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
    ask(&f, &f.parent, "What rhymes with orange?")
        .await
        .unwrap();
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
    let waiting = review(&f).await;
    assert_eq!(waiting.stage, Stage::AwaitingAnswer);
    assert_eq!(waiting.text, "What rhymes with orange?");
    assert_eq!(waiting.scope.device, f.device);
    let id = waiting.scope.turn;
    // Only the parent who asked may answer.
    assert!(matches!(
        f.hub
            .parent(
                &f.other_parent,
                ParentCommand::Answer {
                    device: f.device,
                    turn: id,
                    text: "Nothing.".into(),
                },
            )
            .await,
        Err(Error::Forbidden)
    ));
    answer(&f, id, "Nothing quite does.").await.unwrap();
    assert_eq!(review(&f).await.stage, Stage::AnswerPending);
    assert!(poll(&f).await.playback.is_none());
}

#[tokio::test]
async fn asking_requires_an_unmuted_idle_device_in_the_family_within_the_turn_limit() {
    let f = fixture().await;
    assert!(ask(&f, &f.token, "Why is the sky blue?").await.is_err());
    assert!(ask(&f, &f.parent, "").await.is_err());
    assert!(f
        .hub
        .parent(
            &f.parent,
            ParentCommand::Ask {
                device: Uuid::new_v4(),
                text: "Why is the sky blue?".into(),
            },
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
    assert!(matches!(
        ask(&f, &f.parent, "Why is the sky blue?").await,
        Err(Error::Invalid)
    ));
    f.hub
        .parent(
            &f.parent,
            ParentCommand::StopTalk {
                device: f.device,
                session: talk,
            },
        )
        .await
        .unwrap();
    for _ in 0..8 {
        ask(&f, &f.parent, "Why is the sky blue?").await.unwrap();
    }
    assert!(matches!(
        ask(&f, &f.parent, "Why is the sky blue?").await,
        Err(Error::Invalid)
    ));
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
        ask(&f, &f.parent, "Why is the sky blue?").await,
        Err(Error::Invalid)
    ));
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 8);
}

#[tokio::test]
async fn completing_a_turn_cancelled_meanwhile_still_ends_its_caption() {
    let f = fixture().await;
    let id = speaking(&f).await;
    crate::storage::Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .db
        .execute("UPDATE turns SET completed=1,body=NULL", [])
        .unwrap();
    assert_eq!(list(&f).await.captions.len(), 1);
    assert!(f
        .hub
        .device(&f.token, DeviceCommand::Complete { turn: id })
        .await
        .is_err());
    assert!(list(&f).await.captions.is_empty());
}

async fn action(f: &Fixture, text: &str) -> Result<Output, Error> {
    f.hub
        .device(&f.token, DeviceCommand::ActionSpoken { text: text.into() })
        .await
}

#[tokio::test]
async fn a_basic_action_s_reply_is_shown_to_parents_as_a_caption_and_never_stored() {
    let f = fixture().await;
    let changes = f.hub.subscribe();
    action(&f, "The answer is 1776.").await.unwrap();
    assert!(changes.has_changed().unwrap());
    let listed = list(&f).await;
    assert_eq!(listed.captions.len(), 1);
    assert_eq!(listed.captions[0].text, "The answer is 1776.");
    assert_eq!(listed.captions[0].device, f.device);
    // It is not a turn: nothing to approve, nothing kept.
    assert!(listed.turns.is_empty());
    // A newer reply replaces it.
    action(&f, "Volume 60.").await.unwrap();
    assert_eq!(list(&f).await.captions[0].text, "Volume 60.");
    // Only short plain text.
    for text in ["", "   ", "line\nbreak", &"a".repeat(301)] {
        assert!(
            matches!(action(&f, text).await, Err(Error::Invalid)),
            "{text:?}"
        );
    }
    // Not shown without captions.
    captions(&f, false).await;
    action(&f, "It is 3:05 PM.").await.unwrap();
    assert!(list(&f).await.captions.is_empty());
    // Not while a parent's mute is on.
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
        action(&f, "Volume 60.").await,
        Err(Error::Invalid)
    ));
}
