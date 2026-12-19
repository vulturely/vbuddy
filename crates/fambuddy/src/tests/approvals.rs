//! Asking for a different answer, who asked, and who answered.
use super::{answer, approve, fixture, review, submit, submit_as, Fixture};
use crate::{
    application::{provider::Provider, Hub},
    domain::{
        asker::{AnswerSource, AskChannel, AskerRole},
        policy::Stage,
        AiConfig, Error, PARENT_DEVICE,
    },
    protocol::{DeviceCommand, Output, ParentCommand, View},
    storage::Store,
};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Records every request and the configuration it was sent with.
#[derive(Default)]
struct Recorder(Mutex<Vec<(String, String)>>);
#[async_trait]
impl Provider for Recorder {
    fn destination(&self, config: &AiConfig) -> Result<String, Error> {
        crate::providers::destination(config)
    }
    async fn answer(
        &self,
        config: AiConfig,
        question: crate::application::provider::ApprovedQuestion<'_>,
    ) -> Result<String, Error> {
        let mut requests = self.0.lock().unwrap();
        requests.push((question.text.to_owned(), config.model));
        Ok(format!("Answer {}.", requests.len()))
    }
}

/// The fixture's household with a provider that records what it is asked.
fn recording(f: &Fixture) -> (Hub, Arc<Recorder>) {
    let store = Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let recorder = Arc::new(Recorder::default());
    let hub = Hub::new(store, recorder.clone())
        .with_license_authority(crate::domain::license::testing::authority());
    (hub, recorder)
}

async fn parent(hub: &Hub, f: &Fixture, command: ParentCommand) -> Result<Output, Error> {
    hub.parent(&f.parent, command).await
}

async fn turn(hub: &Hub, f: &Fixture, id: Uuid) -> View {
    parent(hub, f, ParentCommand::List { family: f.family })
        .await
        .unwrap()
        .turns
        .into_iter()
        .find(|view| view.scope.turn == id)
        .unwrap()
}

fn revise(f: &Fixture, turn: Uuid, instruction: &str) -> ParentCommand {
    ParentCommand::Revise {
        device: f.device,
        turn,
        instruction: instruction.into(),
    }
}

async fn submit_to(hub: &Hub, f: &Fixture) -> Uuid {
    let turn = Uuid::new_v4();
    hub.device(
        &f.token,
        DeviceCommand::Submit {
            speaker: f.speaker,
            turn,
            session: Uuid::new_v4(),
            text: "Why is the sky blue?".into(),
        },
    )
    .await
    .unwrap();
    turn
}

async fn approve_on(hub: &Hub, f: &Fixture, id: Uuid) {
    let review = turn(hub, f, id).await.review.unwrap();
    parent(
        hub,
        f,
        ParentCommand::Approve {
            device: f.device,
            turn: id,
            review,
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn revise_sends_the_question_answer_and_instruction_to_the_same_provider_revision() {
    let f = fixture().await;
    let (hub, recorder) = recording(&f);
    let id = submit_to(&hub, &f).await;
    // There is no answer to revise yet.
    assert!(parent(&hub, &f, revise(&f, id, "Shorter.")).await.is_err());
    approve_on(&hub, &f, id).await;
    let first = turn(&hub, &f, id).await;
    assert_eq!(first.stage, Stage::AnswerPending);
    assert_eq!(first.answered_by, AnswerSource::Provider);
    let old = first.review.unwrap();
    for bad in ["", "   ", &"x".repeat(501)] {
        assert!(parent(&hub, &f, revise(&f, id, bad)).await.is_err());
    }
    let revised = parent(&hub, &f, revise(&f, id, "Make it shorter."))
        .await
        .unwrap();
    let second = revised.turns.iter().find(|v| v.scope.turn == id).unwrap();
    assert_eq!(second.stage, Stage::AnswerPending);
    assert_eq!(second.text, "Answer 2.");
    assert_eq!(second.scope, first.scope);
    assert_ne!(second.review.as_ref(), Some(&old));
    {
        let requests = recorder.0.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let (prompt, model) = &requests[1];
        assert_eq!(model, "fixture");
        assert!(prompt.contains("Question:\nWhy is the sky blue?"));
        assert!(prompt.contains("Your previous answer:\nAnswer 1."));
        assert!(prompt.contains("instruction:\nMake it shorter.\n"));
    }
    // The receipt for the first answer approves nothing.
    assert!(parent(
        &hub,
        &f,
        ParentCommand::Approve {
            device: f.device,
            turn: id,
            review: old,
        },
    )
    .await
    .is_err());
    // A different provider is never asked about a turn another provider answered.
    parent(
        &hub,
        &f,
        ParentCommand::SaveProvider {
            device: f.device,
            config: AiConfig {
                provider: "openai".into(),
                model: "replacement".into(),
                api_key: "test-key-not-a-real-secret".into(),
                max_microusd_per_token: 1,
                ..Default::default()
            },
        },
    )
    .await
    .unwrap();
    assert!(parent(&hub, &f, revise(&f, id, "Again.")).await.is_err());
    assert_eq!(recorder.0.lock().unwrap().len(), 2);
    assert_eq!(turn(&hub, &f, id).await.text, "Answer 2.");
}

#[tokio::test]
async fn revise_needs_an_unmuted_device() {
    let f = fixture().await;
    let (hub, recorder) = recording(&f);
    let id = submit_to(&hub, &f).await;
    approve_on(&hub, &f, id).await;
    let mute = |muted| ParentCommand::Configure {
        device: f.device,
        wake_word: "hey buddy".into(),
        muted,
    };
    parent(&hub, &f, mute(true)).await.unwrap();
    assert!(parent(&hub, &f, revise(&f, id, "Shorter.")).await.is_err());
    assert_eq!(recorder.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn parent_device_revisions_go_back_to_the_parent_app_and_are_reviewed_again() {
    let f = fixture().await;
    parent(
        &f.hub,
        &f,
        ParentCommand::SaveProvider {
            device: f.device,
            config: AiConfig {
                provider: PARENT_DEVICE.into(),
                ..Default::default()
            },
        },
    )
    .await
    .unwrap();
    let id = submit(&f).await;
    approve(&f, id).await;
    answer(&f, id, "Light scatters.").await.unwrap();
    let answered = review(&f).await;
    assert_eq!(answered.answered_by, AnswerSource::ParentDevice);
    parent(&f.hub, &f, revise(&f, id, "Use a rainbow example."))
        .await
        .unwrap();
    let waiting = review(&f).await;
    assert_eq!(waiting.stage, Stage::AwaitingAnswer);
    assert!(waiting.review.is_none());
    // The parent's app reads the request the way it reads an approved question.
    assert!(waiting.text.contains("Question:\nWhy is the sky blue?"));
    assert!(waiting
        .text
        .contains("Your previous answer:\nLight scatters."));
    assert!(waiting
        .text
        .contains("instruction:\nUse a rainbow example.\n"));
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
    answer(&f, id, "Rainbows show the colours in light.")
        .await
        .unwrap();
    let pending = review(&f).await;
    assert_eq!(pending.stage, Stage::AnswerPending);
    assert_eq!(pending.text, "Rainbows show the colours in light.");
    // A parent's edit makes the parent the answer's author.
    parent(
        &f.hub,
        &f,
        ParentCommand::Edit {
            device: f.device,
            turn: id,
            text: "Rainbows split light.".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(review(&f).await.answered_by, AnswerSource::Parent);
}

fn label(f: &Fixture, speaker: Uuid, name: &str, role: AskerRole) -> ParentCommand {
    ParentCommand::LabelVoice {
        device: f.device,
        speaker,
        name: name.into(),
        role,
    }
}

#[tokio::test]
async fn parents_label_voices_and_every_turn_records_who_asked() {
    let f = fixture().await;
    let listed = parent(&f.hub, &f, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    // Every enrolled voice is listed for parents, unlabelled ones without a name or role.
    assert_eq!(listed.voice_labels.len(), 2);
    let unlabelled = listed
        .voice_labels
        .iter()
        .find(|label| label.speaker == f.child)
        .unwrap();
    assert_eq!(
        (unlabelled.device, unlabelled.name.as_str(), unlabelled.role),
        (f.device, "", AskerRole::Unspecified)
    );
    let child = submit_as(&f, f.child).await;
    for (speaker, name, role, error) in [
        (Uuid::new_v4(), "Maya", AskerRole::Child, Error::Forbidden),
        (f.child, "", AskerRole::Child, Error::Invalid),
        (f.child, "Maya", AskerRole::Unspecified, Error::Invalid),
    ] {
        let refused = parent(&f.hub, &f, label(&f, speaker, name, role)).await;
        assert_eq!(
            refused.err().map(|e| e.to_string()),
            Some(error.to_string())
        );
    }
    let labelled = parent(&f.hub, &f, label(&f, f.child, " Maya ", AskerRole::Child))
        .await
        .unwrap();
    let maya = labelled
        .voice_labels
        .iter()
        .find(|label| label.speaker == f.child)
        .unwrap();
    assert_eq!((maya.name.as_str(), maya.role), ("Maya", AskerRole::Child));
    // The label applies to new questions; the earlier one keeps its origin.
    let named = submit_as(&f, f.child).await;
    let dad = submit(&f).await;
    let listed = parent(&f.hub, &f, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    let origin = |id| {
        listed
            .turns
            .iter()
            .find(|view| view.scope.turn == id)
            .unwrap()
            .origin
            .clone()
    };
    assert_eq!(
        (
            origin(child).name.as_str(),
            origin(child).role,
            origin(child).channel
        ),
        ("", AskerRole::Child, Some(AskChannel::Voice))
    );
    assert_eq!(
        (origin(named).name.as_str(), origin(named).role),
        ("Maya", AskerRole::Child)
    );
    assert_eq!(
        (origin(dad).name.as_str(), origin(dad).role),
        ("Dad", AskerRole::Parent)
    );
    // Devices never receive labels.
    for command in [DeviceCommand::Poll {}, DeviceCommand::Voices {}] {
        let output = f.hub.device(&f.token, command).await.unwrap();
        assert!(output.voice_labels.is_empty());
    }
}

#[tokio::test]
async fn an_unrecognized_voice_asks_as_a_child_and_an_unknown_one_is_refused() {
    let f = fixture().await;
    // Nil is how the device marks speech whose voice matched no enrolled voice clearly.
    let unrecognized = submit_as(&f, Uuid::nil()).await;
    let listed = parent(&f.hub, &f, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    let view = listed
        .turns
        .iter()
        .find(|view| view.scope.turn == unrecognized)
        .unwrap();
    assert_eq!(
        (
            view.origin.name.as_str(),
            view.origin.role,
            view.origin.channel
        ),
        ("", AskerRole::Child, Some(AskChannel::Voice))
    );
    let made_up = f
        .hub
        .device(
            &f.token,
            DeviceCommand::Submit {
                speaker: Uuid::new_v4(),
                turn: Uuid::new_v4(),
                session: Uuid::new_v4(),
                text: "Why is the sky blue?".into(),
            },
        )
        .await;
    assert_eq!(
        made_up.err().map(|e| e.to_string()),
        Some(Error::Forbidden.to_string())
    );
}

#[tokio::test]
async fn parents_remove_a_voice_and_listening_waits_for_them() {
    let f = fixture().await;
    let remove = |speaker| ParentCommand::RemoveVoice {
        device: f.device,
        speaker,
    };
    let removed = parent(&f.hub, &f, remove(f.child)).await.unwrap();
    assert!(!removed.voice_labels.iter().any(|l| l.speaker == f.child));
    assert!(removed.voice_labels.iter().any(|l| l.speaker == f.speaker));
    // Muted until a parent enables listening, so the device reloads its voices first.
    assert!(removed.settings.iter().all(|settings| settings.muted));
    let voices = f
        .hub
        .device(&f.token, DeviceCommand::Voices {})
        .await
        .unwrap()
        .voices;
    assert!(!voices.iter().any(|voice| voice.id == f.child));
    assert!(voices.iter().any(|voice| voice.id == f.speaker));
    // A voice that is gone, or was never enrolled here, is refused.
    for speaker in [f.child, Uuid::new_v4()] {
        assert_eq!(
            parent(&f.hub, &f, remove(speaker))
                .await
                .err()
                .map(|e| e.to_string()),
            Some(Error::Forbidden.to_string())
        );
    }
}

#[tokio::test]
async fn a_parent_s_own_question_is_recorded_as_the_parent_s_from_the_app() {
    let f = fixture().await;
    let (hub, _) = recording(&f);
    let asked = parent(
        &hub,
        &f,
        ParentCommand::Ask {
            device: f.device,
            text: "What is a comet?".into(),
        },
    )
    .await
    .unwrap();
    let view = &asked.turns[0];
    assert_eq!(view.stage, Stage::AnswerPending);
    assert_eq!(view.answered_by, AnswerSource::Provider);
    assert_eq!(
        (
            view.origin.name.as_str(),
            view.origin.role,
            view.origin.channel
        ),
        ("", AskerRole::Parent, Some(AskChannel::App))
    );
}

#[tokio::test]
async fn a_parent_changes_the_screen_and_sees_what_the_device_reports() {
    use crate::domain::screen::ScreenTheme;
    let f = fixture().await;
    let configured = parent(
        &f.hub,
        &f,
        ParentCommand::ConfigureScreen {
            device: f.device,
            volume: Some(35),
            theme: ScreenTheme::Dark,
            unmute: true,
        },
    )
    .await
    .unwrap();
    let screen = &configured.settings[0].screen;
    assert!(!screen.reported);
    let waiting = screen.request.clone().unwrap();
    assert_eq!(
        (waiting.volume, waiting.theme, waiting.unmute),
        (Some(35), ScreenTheme::Dark, true)
    );
    // The device sees the change in its own settings, applies it and reports back.
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(polled.settings[0].screen.request, Some(waiting.clone()));
    let reported = f
        .hub
        .device(
            &f.token,
            DeviceCommand::ReportScreen {
                request: Some(waiting.id),
                volume: 35,
                theme: ScreenTheme::Dark,
                muted: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(reported.settings[0].screen.request, None);
    let listed = parent(&f.hub, &f, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    let screen = &listed.settings[0].screen;
    assert_eq!(
        (
            screen.reported,
            screen.volume,
            screen.theme,
            screen.muted,
            screen.request.clone()
        ),
        (true, 35, ScreenTheme::Dark, false, None)
    );
    // A parent asking for nothing, or a report out of range, is refused.
    for refused in [
        parent(
            &f.hub,
            &f,
            ParentCommand::ConfigureScreen {
                device: f.device,
                volume: None,
                theme: ScreenTheme::Unspecified,
                unmute: false,
            },
        )
        .await
        .err(),
        f.hub
            .device(
                &f.token,
                DeviceCommand::ReportScreen {
                    request: None,
                    volume: 101,
                    theme: ScreenTheme::Light,
                    muted: false,
                },
            )
            .await
            .err(),
    ] {
        assert_eq!(
            refused.map(|e| e.to_string()),
            Some(Error::Invalid.to_string())
        );
    }
}
