//! A speaker's conversation: approved, spoken exchanges are sent with their next question,
//! never another speaker's and never a rejected answer.
use super::{fixture, Fixture};
use crate::{
    application::{provider::Provider, Hub},
    domain::{conversation::Exchange, policy::Stage, AiConfig, Error, PARENT_DEVICE},
    protocol::{DeviceCommand, Output, ParentCommand, View},
    storage::Store,
};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Records each question and the history it was sent with.
#[derive(Default)]
struct Recorder(Mutex<Vec<(String, Vec<Exchange>)>>);
#[async_trait]
impl Provider for Recorder {
    fn destination(&self, config: &AiConfig) -> Result<String, Error> {
        crate::providers::destination(config)
    }
    async fn answer(
        &self,
        _: AiConfig,
        question: crate::application::provider::ApprovedQuestion<'_>,
    ) -> Result<String, Error> {
        let mut requests = self.0.lock().unwrap();
        requests.push((question.text.to_owned(), question.history.to_vec()));
        Ok(format!("Answer {}.", requests.len()))
    }
}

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

async fn view(hub: &Hub, f: &Fixture, id: Uuid) -> Option<View> {
    parent(hub, f, ParentCommand::List { family: f.family })
        .await
        .unwrap()
        .turns
        .into_iter()
        .find(|view| view.scope.turn == id)
}

async fn approve(hub: &Hub, f: &Fixture, id: Uuid) {
    let review = view(hub, f, id).await.unwrap().review.unwrap();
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

/// Asked aloud by the parent's labelled voice, which the provider answers.
async fn ask_aloud(hub: &Hub, f: &Fixture, text: &str) -> Uuid {
    let turn = Uuid::new_v4();
    hub.device(
        &f.token,
        DeviceCommand::Submit {
            speaker: f.speaker,
            turn,
            session: Uuid::new_v4(),
            text: text.into(),
        },
    )
    .await
    .unwrap();
    turn
}

/// The device claims the approved answer and finishes speaking it.
async fn speak(hub: &Hub, f: &Fixture) -> String {
    let playback = hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .unwrap();
    hub.device(
        &f.token,
        DeviceCommand::Complete {
            turn: playback.turn,
        },
    )
    .await
    .unwrap();
    playback.text
}

/// Asked, both approvals given and spoken.
async fn exchange(hub: &Hub, f: &Fixture, text: &str) -> Uuid {
    let id = ask_aloud(hub, f, text).await;
    approve(hub, f, id).await;
    approve(hub, f, id).await;
    speak(hub, f).await;
    id
}

/// How many exchanges the hub keeps.
fn kept(f: &Fixture) -> i64 {
    let store = Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    store
        .db
        .query_row("SELECT count(*) FROM conversation_exchanges", [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn sent(recorder: &Recorder) -> Vec<(String, Vec<Exchange>)> {
    recorder.0.lock().unwrap().clone()
}

fn pair(question: &str, answer: &str) -> Exchange {
    Exchange {
        question: question.into(),
        answer: answer.into(),
    }
}

#[tokio::test]
async fn spoken_exchanges_are_sent_with_the_same_speakers_next_question() {
    let f = fixture().await;
    let (hub, recorder) = recording(&f);
    exchange(&hub, &f, "What is a star?").await;
    exchange(&hub, &f, "Is the sun one?").await;
    let id = ask_aloud(&hub, &f, "How far away is it?").await;
    approve(&hub, &f, id).await;
    let requests = sent(&recorder);
    assert_eq!(requests[0].1, []);
    assert_eq!(requests[1].1, [pair("What is a star?", "Answer 1.")]);
    assert_eq!(
        requests[2].1,
        [
            pair("What is a star?", "Answer 1."),
            pair("Is the sun one?", "Answer 2.")
        ]
    );
    // The parent's own question from VFAM is another speaker's conversation.
    parent(
        &hub,
        &f,
        ParentCommand::Ask {
            device: f.device,
            text: "And the moon?".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(sent(&recorder)[3].1, []);
}

#[tokio::test]
async fn rejected_answers_never_join_the_conversation() {
    let f = fixture().await;
    let (hub, recorder) = recording(&f);
    let id = ask_aloud(&hub, &f, "What is a star?").await;
    approve(&hub, &f, id).await;
    parent(
        &hub,
        &f,
        ParentCommand::Cancel {
            device: f.device,
            turn: id,
        },
    )
    .await
    .unwrap();
    let next = ask_aloud(&hub, &f, "Is the sun one?").await;
    approve(&hub, &f, next).await;
    assert_eq!(sent(&recorder)[1].1, []);
}

#[tokio::test]
async fn muting_or_forgetting_the_voice_ends_its_conversation() {
    let f = fixture().await;
    let (hub, recorder) = recording(&f);
    exchange(&hub, &f, "What is a star?").await;
    for muted in [true, false] {
        parent(
            &hub,
            &f,
            ParentCommand::Configure {
                device: f.device,
                wake_word: "hey buddy".into(),
                muted,
            },
        )
        .await
        .unwrap();
    }
    let id = ask_aloud(&hub, &f, "Is the sun one?").await;
    approve(&hub, &f, id).await;
    assert_eq!(sent(&recorder)[1].1, []);
    approve(&hub, &f, id).await;
    speak(&hub, &f).await;
    assert_eq!(kept(&f), 1);
    parent(
        &hub,
        &f,
        ParentCommand::RemoveVoice {
            device: f.device,
            speaker: f.speaker,
        },
    )
    .await
    .unwrap();
    assert_eq!(kept(&f), 0);
}

#[tokio::test]
async fn an_announcement_shows_its_text_while_it_waits_and_is_spoken() {
    let f = fixture().await;
    let (hub, recorder) = recording(&f);
    parent(
        &hub,
        &f,
        ParentCommand::Announce {
            device: f.device,
            text: "Dinner is ready".into(),
        },
    )
    .await
    .unwrap();
    let listed = parent(&hub, &f, ParentCommand::List { family: f.family })
        .await
        .unwrap()
        .turns;
    let announced = &listed[0];
    assert_eq!(announced.stage, Stage::AnswerApproved);
    assert_eq!(announced.text, "Dinner is ready");
    assert!(announced.question.is_empty());
    assert!(announced.review.is_none());
    let id = announced.scope.turn;
    hub.device(&f.token, DeviceCommand::Poll {}).await.unwrap();
    let speaking = view(&hub, &f, id).await.unwrap();
    assert_eq!(speaking.stage, Stage::PlaybackClaimed);
    assert_eq!(speaking.text, "Dinner is ready");
    hub.device(&f.token, DeviceCommand::Complete { turn: id })
        .await
        .unwrap();
    assert!(view(&hub, &f, id).await.is_none(), "a spoken turn leaves");
    // An announcement is no exchange of the parent's conversation.
    parent(
        &hub,
        &f,
        ParentCommand::Ask {
            device: f.device,
            text: "What did you say?".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(sent(&recorder)[0].1, []);
}

#[tokio::test]
async fn an_approved_answer_shows_the_question_it_answers() {
    let f = fixture().await;
    let (hub, _) = recording(&f);
    let id = ask_aloud(&hub, &f, "What is a star?").await;
    assert!(view(&hub, &f, id).await.unwrap().question.is_empty());
    approve(&hub, &f, id).await;
    let pending = view(&hub, &f, id).await.unwrap();
    assert_eq!(pending.question, "What is a star?");
    approve(&hub, &f, id).await;
    let approved = view(&hub, &f, id).await.unwrap();
    assert_eq!(approved.stage, Stage::AnswerApproved);
    assert_eq!(approved.text, "Answer 1.");
    assert_eq!(approved.question, "What is a star?");
    assert!(approved.history.is_empty());
}

async fn use_parent_device(hub: &Hub, f: &Fixture) {
    parent(
        hub,
        f,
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
}

/// Approved, answered by this parent's device, approved again and spoken.
async fn parent_device_exchange(hub: &Hub, f: &Fixture, text: &str, answer: &str) -> Uuid {
    let id = ask_aloud(hub, f, text).await;
    approve(hub, f, id).await;
    parent(
        hub,
        f,
        ParentCommand::Answer {
            device: f.device,
            turn: id,
            text: answer.into(),
        },
    )
    .await
    .unwrap();
    approve(hub, f, id).await;
    speak(hub, f).await;
    id
}

#[tokio::test]
async fn a_new_provider_never_receives_the_previous_ones_conversation() {
    let f = fixture().await;
    let (hub, _) = recording(&f);
    exchange(&hub, &f, "What is a star?").await;
    assert_eq!(kept(&f), 1);
    use_parent_device(&hub, &f).await;
    assert_eq!(
        kept(&f),
        0,
        "changing the provider deletes the conversation"
    );
    let id = ask_aloud(&hub, &f, "Is the sun one?").await;
    approve(&hub, &f, id).await;
    let waiting = view(&hub, &f, id).await.unwrap();
    assert_eq!(waiting.stage, Stage::AwaitingAnswer);
    assert!(waiting.history.is_empty());
}

#[tokio::test]
async fn only_the_approving_parent_gets_the_conversation_for_its_devices_ai() {
    let f = fixture().await;
    let (hub, _) = recording(&f);
    use_parent_device(&hub, &f).await;
    parent_device_exchange(&hub, &f, "What is a star?", "A ball of hot gas.").await;
    let id = ask_aloud(&hub, &f, "Is the sun one?").await;
    approve(&hub, &f, id).await;
    let waiting = view(&hub, &f, id).await.unwrap();
    assert_eq!(waiting.stage, Stage::AwaitingAnswer);
    assert_eq!(waiting.text, "Is the sun one?");
    assert_eq!(
        waiting.history,
        [pair("What is a star?", "A ball of hot gas.")]
    );
    // Another parent sees the question waiting, never the conversation.
    let other = hub
        .parent(&f.other_parent, ParentCommand::List { family: f.family })
        .await
        .unwrap()
        .turns
        .into_iter()
        .find(|view| view.scope.turn == id)
        .unwrap();
    assert_eq!(other.stage, Stage::AwaitingAnswer);
    assert!(other.history.is_empty());
    // The gateway sends it to the approving parent's app oldest first.
    let sent = crate::grpc::TurnReview::from(waiting);
    assert_eq!(sent.question, "Is the sun one?");
    assert_eq!(
        sent.history,
        [crate::grpc::ConversationExchange {
            question: "What is a star?".into(),
            answer: "A ball of hot gas.".into(),
        }]
    );
}

#[tokio::test]
async fn what_never_left_the_device_is_never_sent_to_a_cloud_ai() {
    let f = fixture().await;
    let (hub, recorder) = recording(&f);
    // A child's question no AI on the device could answer, answered by a parent.
    let child = |text: &str| {
        let text = text.to_owned();
        let hub = &hub;
        let f = &f;
        async move {
            let turn = Uuid::new_v4();
            hub.device(
                &f.token,
                DeviceCommand::Submit {
                    speaker: f.child,
                    turn,
                    session: Uuid::new_v4(),
                    text,
                },
            )
            .await
            .unwrap();
            approve(hub, f, turn).await;
            turn
        }
    };
    let first = child("Where do I live?").await;
    assert_eq!(
        view(&hub, &f, first).await.unwrap().stage,
        Stage::NeedsParent
    );
    parent(
        &hub,
        &f,
        ParentCommand::Edit {
            device: f.device,
            turn: first,
            text: "At home with us.".into(),
        },
    )
    .await
    .unwrap();
    approve(&hub, &f, first).await;
    // The fixed reply and the parent's answer.
    speak(&hub, &f).await;
    speak(&hub, &f).await;
    assert_eq!(kept(&f), 1, "kept for the device, never sent away");
    let second = child("Why is the sky blue?").await;
    parent(
        &hub,
        &f,
        ParentCommand::AskCloud {
            device: f.device,
            turn: second,
        },
    )
    .await
    .unwrap();
    let requests = sent(&recorder);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "Why is the sky blue?");
    assert_eq!(requests[0].1, []);
}

#[tokio::test]
async fn stopping_an_answer_while_it_is_spoken_removes_it_from_the_conversation() {
    let f = fixture().await;
    let (hub, _) = recording(&f);
    let id = ask_aloud(&hub, &f, "What is a star?").await;
    approve(&hub, &f, id).await;
    approve(&hub, &f, id).await;
    hub.device(&f.token, DeviceCommand::Poll {}).await.unwrap();
    assert_eq!(kept(&f), 1);
    parent(
        &hub,
        &f,
        ParentCommand::Cancel {
            device: f.device,
            turn: id,
        },
    )
    .await
    .unwrap();
    assert_eq!(kept(&f), 0);
}

#[tokio::test]
async fn an_approved_answer_can_be_stopped_before_it_is_spoken() {
    let f = fixture().await;
    let (hub, _) = recording(&f);
    let id = ask_aloud(&hub, &f, "What is a star?").await;
    approve(&hub, &f, id).await;
    approve(&hub, &f, id).await;
    assert_eq!(
        view(&hub, &f, id).await.unwrap().stage,
        Stage::AnswerApproved
    );
    parent(
        &hub,
        &f,
        ParentCommand::Cancel {
            device: f.device,
            turn: id,
        },
    )
    .await
    .unwrap();
    assert!(view(&hub, &f, id).await.is_none());
    assert!(hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .is_none());
    assert_eq!(kept(&f), 0);
}

#[tokio::test]
async fn the_conversation_ends_after_its_window_on_revoke_reset_and_sign_out() {
    let f = fixture().await;
    let (hub, _) = recording(&f);
    let age = |minutes: i64| {
        let store = Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
        store
            .db
            .execute(
                "UPDATE conversation_exchanges SET at=?1",
                [chrono::Utc::now().timestamp_millis() - minutes * 60_000],
            )
            .unwrap();
    };
    // Within the window it stays; past it, the next request prunes it.
    exchange(&hub, &f, "What is a star?").await;
    age(29);
    parent(&hub, &f, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    assert_eq!(kept(&f), 1);
    age(31);
    parent(&hub, &f, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    assert_eq!(kept(&f), 0);
    // A parent's own questions from VFAM end when that parent signs out.
    let asked = parent(
        &hub,
        &f,
        ParentCommand::Ask {
            device: f.device,
            text: "And the moon?".into(),
        },
    )
    .await
    .unwrap()
    .turns
    .remove(0)
    .scope
    .turn;
    approve(&hub, &f, asked).await;
    speak(&hub, &f).await;
    assert_eq!(kept(&f), 1);
    parent(&hub, &f, ParentCommand::Logout {}).await.unwrap();
    assert_eq!(kept(&f), 0);
    // An administrative reset ends every conversation.
    let f = fixture().await;
    let (hub, _) = recording(&f);
    exchange(&hub, &f, "What is a star?").await;
    Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .revoke_phones()
        .unwrap();
    assert_eq!(kept(&f), 0);
    // Revoking the device ends its conversations.
    let f = fixture().await;
    let (hub, _) = recording(&f);
    exchange(&hub, &f, "What is a star?").await;
    parent(&hub, &f, ParentCommand::Revoke { device: f.device })
        .await
        .unwrap();
    assert_eq!(kept(&f), 0);
}
