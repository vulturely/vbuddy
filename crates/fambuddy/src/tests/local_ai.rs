//! On-device AI: who answers which question, the child rule and its fixed reply, asking
//! the cloud for a turn that waits for a parent, revisions and the license gate. The
//! on-device model is a fake adapter; the household is the shared fixture's.
use super::{fixture, submit, submit_as, Fixture};
use crate::{
    application::{
        ports::local_ai::{LocalAi, LocalPrompt},
        provider::Provider,
        Hub,
    },
    domain::{
        asker::AnswerSource,
        license::{self, testing},
        local_ai::{
            AiMode, FIXED_REPLY, MAX_TOKENS, STORY_MAX_TOKENS, STORY_PROMPT, SYSTEM_PROMPT,
            UNSURE_MARKER,
        },
        policy::Stage,
        AiConfig, Error,
    },
    protocol::{DeviceCommand, Output, ParentCommand, Settings, View},
    storage::Store,
};
use async_trait::async_trait;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

/// What the fake on-device model does with a question.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Behaviour {
    Answer,
    Unsure,
    Fail,
    /// Takes longer than the time budget.
    Hang,
    /// Replies with exactly this.
    Say(&'static str),
}

/// A fake on-device model that records the questions it was asked.
struct FakeLocal {
    behaviour: Mutex<Behaviour>,
    healthy: Mutex<bool>,
    asked: Mutex<Vec<String>>,
    /// For each question, whether it was asked with the story instructions.
    stories: Mutex<Vec<bool>>,
}
impl FakeLocal {
    fn new(behaviour: Behaviour) -> Arc<Self> {
        Arc::new(Self {
            behaviour: Mutex::new(behaviour),
            healthy: Mutex::new(true),
            asked: Mutex::new(vec![]),
            stories: Mutex::new(vec![]),
        })
    }
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}
#[async_trait]
impl LocalAi for FakeLocal {
    async fn reply(&self, prompt: LocalPrompt<'_>) -> Result<String, Error> {
        let story = match (prompt.system, prompt.max_tokens) {
            (SYSTEM_PROMPT, MAX_TOKENS) => false,
            (STORY_PROMPT, STORY_MAX_TOKENS) => true,
            _ => panic!("unexpected instructions"),
        };
        self.stories.lock().unwrap().push(story);
        self.asked.lock().unwrap().push(prompt.question.to_owned());
        let behaviour = *self.behaviour.lock().unwrap();
        match behaviour {
            Behaviour::Answer => Ok(format!("Local answer {}.", self.asked().len())),
            Behaviour::Unsure => Ok(UNSURE_MARKER.into()),
            Behaviour::Say(reply) => Ok(reply.into()),
            Behaviour::Fail => Err(Error::Provider),
            Behaviour::Hang => {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok("Too late.".into())
            }
        }
    }
    async fn healthy(&self) -> bool {
        *self.healthy.lock().unwrap()
    }
}

/// A provider (the cloud) that records what it is asked.
#[derive(Default)]
struct Cloud(Mutex<Vec<String>>);
impl Cloud {
    fn asked(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}
#[async_trait]
impl Provider for Cloud {
    fn destination(&self, config: &AiConfig) -> Result<String, Error> {
        crate::providers::destination(config)
    }
    async fn answer(
        &self,
        _: AiConfig,
        question: crate::application::provider::ApprovedQuestion<'_>,
    ) -> Result<String, Error> {
        let mut asked = self.0.lock().unwrap();
        asked.push(question.text.to_owned());
        Ok(format!("Cloud answer {}.", asked.len()))
    }
}

struct Household {
    hub: Hub,
    local: Arc<FakeLocal>,
    cloud: Arc<Cloud>,
}

/// The fixture's household on a hub with this on-device model, checked healthy.
async fn household(f: &Fixture, behaviour: Behaviour) -> Household {
    let local = FakeLocal::new(behaviour);
    let cloud = Arc::new(Cloud::default());
    let hub = Hub::new(
        Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap(),
        cloud.clone(),
    )
    .with_license_authority(testing::authority())
    .with_local_ai(local.clone())
    .with_local_budget(Duration::from_millis(300));
    hub.check_local_ai().await;
    Household { hub, local, cloud }
}

async fn parent(h: &Household, f: &Fixture, command: ParentCommand) -> Result<Output, Error> {
    h.hub.parent(&f.parent, command).await
}
async fn list(h: &Household, f: &Fixture) -> Output {
    parent(h, f, ParentCommand::List { family: f.family })
        .await
        .unwrap()
}
async fn view(h: &Household, f: &Fixture, id: Uuid) -> Option<View> {
    list(h, f)
        .await
        .turns
        .into_iter()
        .find(|view| view.scope.turn == id)
}
async fn settings(h: &Household, f: &Fixture) -> Settings {
    list(h, f).await.settings.remove(0)
}
/// Waits for the background on-device answer to move the turn out of `AwaitingAnswer`.
async fn settled(h: &Household, f: &Fixture, id: Uuid) -> Option<View> {
    for _ in 0..200 {
        let current = view(h, f, id).await;
        if current
            .as_ref()
            .is_none_or(|view| view.stage != Stage::AwaitingAnswer)
        {
            return current;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the on-device answer never arrived");
}
/// Approves the pending question and waits for whoever answers it.
async fn approve(h: &Household, f: &Fixture, id: Uuid) -> Option<View> {
    let review = view(h, f, id).await.unwrap().review.unwrap();
    parent(
        h,
        f,
        ParentCommand::Approve {
            device: f.device,
            turn: id,
            review,
        },
    )
    .await
    .unwrap();
    settled(h, f, id).await
}
async fn mode(h: &Household, f: &Fixture, mode: AiMode) {
    parent(
        h,
        f,
        ParentCommand::ConfigureAiMode {
            device: f.device,
            mode,
        },
    )
    .await
    .unwrap();
}
fn ask_cloud(f: &Fixture, turn: Uuid) -> ParentCommand {
    ParentCommand::AskCloud {
        device: f.device,
        turn,
    }
}
/// What the device is given to speak now.
async fn spoken(h: &Household, f: &Fixture) -> Option<String> {
    h.hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .map(|playback| playback.text)
}
async fn license(h: &Household, f: &Fixture, features: &[&str]) {
    parent(
        h,
        f,
        ParentCommand::InstallLicense {
            device: f.device,
            token: testing::token(features),
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_child_s_question_is_answered_on_the_device_and_still_needs_approval() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Answer).await;
    let settings = settings(&h, &f).await;
    assert!(settings.local_ai);
    assert_eq!(settings.ai_mode, AiMode::LocalFirst);
    let id = submit_as(&f, f.child).await;
    let answered = approve(&h, &f, id).await.unwrap();
    assert_eq!(answered.stage, Stage::AnswerPending);
    assert_eq!(answered.answered_by, AnswerSource::Local);
    assert_eq!(answered.text, "Local answer 1.");
    assert_eq!(h.local.asked(), ["Why is the sky blue?"]);
    assert!(h.cloud.asked().is_empty());
    // Nothing is spoken before the parent approves the answer.
    assert_eq!(spoken(&h, &f).await, None);
    parent(
        &h,
        &f,
        ParentCommand::Approve {
            device: f.device,
            turn: id,
            review: answered.review.unwrap(),
        },
    )
    .await
    .unwrap();
    assert_eq!(spoken(&h, &f).await.as_deref(), Some("Local answer 1."));
}

#[tokio::test]
async fn when_the_device_cannot_answer_a_child_buddy_says_so_and_a_parent_is_needed() {
    for case in [
        "unsure",
        "error",
        "time budget",
        "not running",
        "no on-device AI",
    ] {
        let f = fixture().await;
        let behaviour = match case {
            "unsure" => Behaviour::Unsure,
            "error" => Behaviour::Fail,
            "time budget" => Behaviour::Hang,
            _ => Behaviour::Answer,
        };
        let h = household(&f, behaviour).await;
        let h = match case {
            "not running" => {
                *h.local.healthy.lock().unwrap() = false;
                h.hub.check_local_ai().await;
                h
            }
            "no on-device AI" => Household {
                hub: Hub::new(
                    Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap(),
                    h.cloud.clone(),
                )
                .with_license_authority(testing::authority()),
                ..h
            },
            _ => h,
        };
        assert_eq!(
            settings(&h, &f).await.local_ai,
            matches!(case, "unsure" | "error" | "time budget"),
            "{case}"
        );
        let id = submit_as(&f, f.child).await;
        let waiting = approve(&h, &f, id).await.unwrap();
        assert_eq!(waiting.stage, Stage::NeedsParent, "{case}");
        // Parents see the question; there is nothing to approve.
        assert_eq!(waiting.text, "Why is the sky blue?", "{case}");
        assert!(waiting.review.is_none(), "{case}");
        // The FamBuddy says the fixed sentence at once, without an approval.
        assert_eq!(spoken(&h, &f).await.as_deref(), Some(FIXED_REPLY), "{case}");
        // The cloud is never asked on the child's behalf.
        assert!(h.cloud.asked().is_empty(), "{case}");
        // A parent may choose the cloud for this turn; its answer waits for approval.
        let answered = parent(&h, &f, ask_cloud(&f, id)).await.unwrap();
        let answer = answered
            .turns
            .iter()
            .find(|view| view.scope.turn == id)
            .unwrap();
        assert_eq!(answer.stage, Stage::AnswerPending, "{case}");
        assert_eq!(answer.answered_by, AnswerSource::Cloud, "{case}");
        assert_eq!(h.cloud.asked(), ["Why is the sky blue?"], "{case}");
    }
}

#[tokio::test]
async fn the_license_gates_on_device_ai() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Answer).await;
    license(&h, &f, &[license::REMOTE_ACCESS]).await;
    assert!(!settings(&h, &f).await.local_ai);
    let id = submit_as(&f, f.child).await;
    assert_eq!(approve(&h, &f, id).await.unwrap().stage, Stage::NeedsParent);
    assert!(h.local.asked().is_empty());
    // A parent's question goes to the provider as if there were no on-device AI.
    let id = submit(&f).await;
    let answered = approve(&h, &f, id).await.unwrap();
    assert_eq!(answered.answered_by, AnswerSource::Provider);
    assert!(h.local.asked().is_empty());
    license(&h, &f, &[license::ON_DEVICE_AI]).await;
    assert!(settings(&h, &f).await.local_ai);
}

#[tokio::test]
async fn a_parent_s_question_follows_the_family_ai_mode() {
    // (mode, on-device behaviour) -> who answers; None: the turn is cancelled, as when a
    // provider fails.
    let table = [
        (
            AiMode::LocalFirst,
            Behaviour::Answer,
            Some(AnswerSource::Local),
        ),
        (
            AiMode::LocalFirst,
            Behaviour::Unsure,
            Some(AnswerSource::Provider),
        ),
        (
            AiMode::LocalFirst,
            Behaviour::Hang,
            Some(AnswerSource::Provider),
        ),
        (
            AiMode::LocalOnly,
            Behaviour::Answer,
            Some(AnswerSource::Local),
        ),
        (AiMode::LocalOnly, Behaviour::Fail, None),
        (
            AiMode::CloudOnly,
            Behaviour::Answer,
            Some(AnswerSource::Provider),
        ),
    ];
    for (chosen, behaviour, answered_by) in table {
        let f = fixture().await;
        let h = household(&f, behaviour).await;
        mode(&h, &f, chosen).await;
        assert_eq!(settings(&h, &f).await.ai_mode, chosen);
        let id = submit(&f).await;
        let answered = approve(&h, &f, id).await.unwrap();
        let label = format!("{chosen:?}");
        match answered_by {
            Some(source) => {
                assert_eq!(answered.stage, Stage::AnswerPending, "{label}");
                assert_eq!(answered.answered_by, source, "{label}");
            }
            None => assert_eq!(answered.stage, Stage::Cancelled, "{label}"),
        }
        let local = usize::from(chosen != AiMode::CloudOnly);
        assert_eq!(h.local.asked().len(), local, "{label}");
        let cloud = usize::from(answered_by == Some(AnswerSource::Provider));
        assert_eq!(h.cloud.asked().len(), cloud, "{label}");
        // A parent's failed question is not spoken about.
        assert_eq!(spoken(&h, &f).await, None, "{label}");
    }
}

#[tokio::test]
async fn a_parent_s_question_from_the_app_is_answered_on_the_device_first() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Answer).await;
    let asked = parent(
        &h,
        &f,
        ParentCommand::Ask {
            device: f.device,
            text: "Why is the sky blue?".into(),
        },
    )
    .await
    .unwrap();
    // The command returns at once; the answer arrives in the background.
    let id = asked.turns[0].scope.turn;
    let answered = settled(&h, &f, id).await.unwrap();
    assert_eq!(answered.answered_by, AnswerSource::Local);
}

#[tokio::test]
async fn a_revision_goes_back_to_the_ai_that_wrote_the_answer() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Answer).await;
    let id = submit_as(&f, f.child).await;
    approve(&h, &f, id).await.unwrap();
    parent(
        &h,
        &f,
        ParentCommand::Revise {
            device: f.device,
            turn: id,
            instruction: "Shorter.".into(),
        },
    )
    .await
    .unwrap();
    let revised = settled(&h, &f, id).await.unwrap();
    assert_eq!(revised.answered_by, AnswerSource::Local);
    assert_eq!(revised.text, "Local answer 2.");
    let asked = h.local.asked();
    assert!(asked[1].contains("Local answer 1.") && asked[1].contains("Shorter."));
    assert!(h.cloud.asked().is_empty());
    // A cloud answer the parent chose goes back to the cloud.
    *h.local.behaviour.lock().unwrap() = Behaviour::Unsure;
    let id = submit_as(&f, f.child).await;
    approve(&h, &f, id).await.unwrap();
    parent(&h, &f, ask_cloud(&f, id)).await.unwrap();
    let revised = parent(
        &h,
        &f,
        ParentCommand::Revise {
            device: f.device,
            turn: id,
            instruction: "Simpler.".into(),
        },
    )
    .await
    .unwrap();
    let revised = revised
        .turns
        .iter()
        .find(|view| view.scope.turn == id)
        .unwrap();
    assert_eq!(revised.answered_by, AnswerSource::Cloud);
    assert_eq!(h.cloud.asked().len(), 2);
    assert!(h.cloud.asked()[1].contains("Simpler."));
    assert_eq!(h.local.asked().len(), 3);
}

#[tokio::test]
async fn revising_a_parent_s_answer_to_a_child_never_reaches_the_cloud() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Unsure).await;
    let id = submit_as(&f, f.child).await;
    assert_eq!(approve(&h, &f, id).await.unwrap().stage, Stage::NeedsParent);
    // A parent answers the waiting question from their app, then asks for another answer.
    parent(
        &h,
        &f,
        ParentCommand::Answer {
            device: f.device,
            turn: id,
            text: "Light scatters.".into(),
        },
    )
    .await
    .unwrap();
    parent(
        &h,
        &f,
        ParentCommand::Revise {
            device: f.device,
            turn: id,
            instruction: "Simpler.".into(),
        },
    )
    .await
    .unwrap();
    // Routed like a new child question: the device, then a parent; never the cloud.
    let revised = settled(&h, &f, id).await.unwrap();
    assert_eq!(revised.stage, Stage::NeedsParent);
    assert!(h.cloud.asked().is_empty());
}

#[tokio::test]
async fn only_a_turn_waiting_for_a_parent_may_go_to_the_cloud() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Unsure).await;
    // Not before the question is approved, and not for a question nobody failed.
    let pending = submit_as(&f, f.child).await;
    assert!(parent(&h, &f, ask_cloud(&f, pending)).await.is_err());
    let id = submit_as(&f, f.child).await;
    assert_eq!(approve(&h, &f, id).await.unwrap().stage, Stage::NeedsParent);
    // Not for a turn this device does not have.
    assert!(matches!(
        h.hub
            .parent(&f.other_parent, ask_cloud(&f, Uuid::new_v4()))
            .await,
        Err(Error::Invalid)
    ));
    assert!(h.cloud.asked().is_empty());
    // A parent may answer it themselves instead; the answer waits for approval.
    let edited = parent(
        &h,
        &f,
        ParentCommand::Edit {
            device: f.device,
            turn: id,
            text: "Ask me after dinner.".into(),
        },
    )
    .await
    .unwrap();
    let edited = edited
        .turns
        .iter()
        .find(|view| view.scope.turn == id)
        .unwrap();
    assert_eq!(edited.stage, Stage::AnswerPending);
    assert_eq!(edited.answered_by, AnswerSource::Parent);
    // Once answered it no longer waits for a parent.
    assert!(parent(&h, &f, ask_cloud(&f, id)).await.is_err());
    // Another one: answered from a parent's app, or cancelled.
    let id = submit_as(&f, f.child).await;
    approve(&h, &f, id).await.unwrap();
    let answered = h
        .hub
        .parent(
            &f.other_parent,
            ParentCommand::Answer {
                device: f.device,
                turn: id,
                text: "Light scatters.".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        answered
            .turns
            .iter()
            .find(|view| view.scope.turn == id)
            .unwrap()
            .answered_by,
        AnswerSource::ParentDevice
    );
    let id = submit_as(&f, f.child).await;
    approve(&h, &f, id).await.unwrap();
    parent(
        &h,
        &f,
        ParentCommand::Cancel {
            device: f.device,
            turn: id,
        },
    )
    .await
    .unwrap();
    assert!(view(&h, &f, id).await.is_none());
    // Muted: refused.
    let id = submit_as(&f, f.child).await;
    approve(&h, &f, id).await.unwrap();
    parent(
        &h,
        &f,
        ParentCommand::Configure {
            device: f.device,
            wake_word: "hey buddy".into(),
            muted: true,
        },
    )
    .await
    .unwrap();
    assert!(parent(&h, &f, ask_cloud(&f, id)).await.is_err());
    assert!(h.cloud.asked().is_empty());
}

#[tokio::test]
async fn without_a_provider_the_device_answers_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("home.db"), &[7; 32]).unwrap();
    let (family, device, token) = store.initialize().unwrap();
    let child = store.enroll(device, vec![vec![1.0; 128]; 3]).unwrap();
    let code = store.phone_code().unwrap();
    let parent_token = store.pair_phone(&code).unwrap().token;
    let local = FakeLocal::new(Behaviour::Unsure);
    let cloud = Arc::new(Cloud::default());
    let hub = Hub::new(store, cloud.clone())
        .with_license_authority(testing::authority())
        .with_local_ai(local.clone())
        .with_local_budget(Duration::from_millis(300));
    hub.check_local_ai().await;
    hub.parent(
        &parent_token,
        ParentCommand::Configure {
            device,
            wake_word: "hey buddy".into(),
            muted: false,
        },
    )
    .await
    .unwrap();
    let listed = hub
        .parent(&parent_token, ParentCommand::List { family })
        .await
        .unwrap();
    // No provider: local only, and nothing is licensed yet.
    assert_eq!(listed.settings[0].ai_mode, AiMode::LocalOnly);
    assert!(!listed.settings[0].local_ai);
    let turn = Uuid::new_v4();
    hub.device(
        &token,
        DeviceCommand::Submit {
            speaker: child,
            turn,
            session: Uuid::new_v4(),
            text: "Why is the sky blue?".into(),
        },
    )
    .await
    .unwrap();
    let listed = hub
        .parent(&parent_token, ParentCommand::List { family })
        .await
        .unwrap();
    assert_eq!(listed.turns[0].destination, "On-device AI");
    hub.parent(
        &parent_token,
        ParentCommand::Approve {
            device,
            turn,
            review: listed.turns[0].review.clone().unwrap(),
        },
    )
    .await
    .unwrap();
    let listed = hub
        .parent(&parent_token, ParentCommand::List { family })
        .await
        .unwrap();
    let waiting = listed
        .turns
        .iter()
        .find(|view| view.scope.turn == turn)
        .unwrap();
    assert_eq!(waiting.stage, Stage::NeedsParent);
    // There is no cloud to ask, and the parent is told so.
    let refused = hub
        .parent(&parent_token, ParentCommand::AskCloud { device, turn })
        .await
        .err()
        .map(|error| error.to_string());
    let unlicensed = "No AI could answer this: its on-device AI needs a FamBuddy license with On-device AI, and no AI provider is set up. Install a license with On-device AI, or choose an AI provider.";
    assert_eq!(refused.as_deref(), Some(unlicensed));
    // A parent's own question has no AI to answer it at all.
    let refused = hub
        .parent(
            &parent_token,
            ParentCommand::Ask {
                device,
                text: "Why?".into(),
            },
        )
        .await
        .err()
        .map(|error| error.to_string());
    assert_eq!(refused.as_deref(), Some(unlicensed));
    assert!(cloud.asked().is_empty());
}

#[tokio::test]
async fn the_mode_is_kept_per_device_and_unspecified_returns_to_the_default() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Answer).await;
    mode(&h, &f, AiMode::CloudOnly).await;
    // A restarted hub keeps it.
    let restarted = household(&f, Behaviour::Answer).await;
    assert_eq!(settings(&restarted, &f).await.ai_mode, AiMode::CloudOnly);
    mode(&restarted, &f, AiMode::Unspecified).await;
    assert_eq!(settings(&restarted, &f).await.ai_mode, AiMode::LocalFirst);
    // Devices see the same settings.
    let device = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(device.settings[0].ai_mode, AiMode::LocalFirst);
}

/// A question asked aloud with this text by this enrolled voice.
async fn ask_aloud(f: &Fixture, speaker: Uuid, text: &str) -> Uuid {
    let turn = Uuid::new_v4();
    f.hub
        .device(
            &f.token,
            DeviceCommand::Submit {
                speaker,
                turn,
                session: Uuid::new_v4(),
                text: text.into(),
            },
        )
        .await
        .unwrap();
    turn
}

#[tokio::test]
async fn a_story_is_told_by_the_device_with_the_story_instructions_and_still_needs_approval() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Say("Once upon a time, a kind dragon slept.")).await;
    let id = ask_aloud(&f, f.child, "Tell me a bedtime story about a dragon").await;
    // The question waits for approval like any other.
    assert_eq!(
        view(&h, &f, id).await.unwrap().stage,
        Stage::QuestionPending
    );
    assert!(h.local.asked().is_empty());
    let told = approve(&h, &f, id).await.unwrap();
    assert_eq!(told.stage, Stage::AnswerPending);
    assert_eq!(told.answered_by, AnswerSource::Local);
    assert_eq!(told.text, "Once upon a time, a kind dragon slept.");
    assert_eq!(*h.local.stories.lock().unwrap(), [true]);
    assert_eq!(spoken(&h, &f).await, None);
    // A different version keeps the story instructions.
    parent(
        &h,
        &f,
        ParentCommand::Revise {
            device: f.device,
            turn: id,
            instruction: "Make it about a sleepy dragon.".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        settled(&h, &f, id).await.unwrap().stage,
        Stage::AnswerPending
    );
    assert_eq!(*h.local.stories.lock().unwrap(), [true, true]);
    // Other questions keep the usual instructions.
    let id = submit_as(&f, f.child).await;
    approve(&h, &f, id).await.unwrap();
    assert_eq!(*h.local.stories.lock().unwrap(), [true, true, false]);
    assert!(h.cloud.asked().is_empty());
}

#[tokio::test]
async fn a_story_the_device_cannot_tell_follows_the_child_rule() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Hang).await;
    let id = ask_aloud(&f, f.child, "tell me a story about a pirate").await;
    assert_eq!(approve(&h, &f, id).await.unwrap().stage, Stage::NeedsParent);
    assert_eq!(spoken(&h, &f).await.as_deref(), Some(FIXED_REPLY));
    assert!(h.cloud.asked().is_empty());
}

#[tokio::test]
async fn on_device_arithmetic_is_checked_against_the_exact_result() {
    // Right: the answer waits for approval as usual.
    let f = fixture().await;
    let h = household(&f, Behaviour::Say("37 times 48 is 1,776.")).await;
    let id = ask_aloud(&f, f.child, "What is 37 times 48?").await;
    let right = approve(&h, &f, id).await.unwrap();
    assert_eq!(right.stage, Stage::AnswerPending);
    assert_eq!(right.text, "37 times 48 is 1,776.");

    // Wrong, for a child: the fixed reply, and the question waits for a parent.
    let f = fixture().await;
    let h = household(&f, Behaviour::Say("37 times 48 is 1,767.")).await;
    let id = ask_aloud(&f, f.child, "What is 37 times 48?").await;
    let wrong = approve(&h, &f, id).await.unwrap();
    assert_eq!(wrong.stage, Stage::NeedsParent);
    assert_eq!(wrong.text, "What is 37 times 48?");
    assert_eq!(spoken(&h, &f).await.as_deref(), Some(FIXED_REPLY));
    assert!(h.cloud.asked().is_empty());

    // Wrong, for a parent in local-first mode: the cloud answers instead.
    let id = ask_aloud(&f, f.speaker, "Solve 2x + 3 = 7").await;
    let answered = approve(&h, &f, id).await.unwrap();
    assert_eq!(answered.stage, Stage::AnswerPending);
    assert_eq!(answered.answered_by, AnswerSource::Provider);
    assert_eq!(h.cloud.asked(), ["Solve 2x + 3 = 7"]);
    // Local only: no answer, as when the on-device AI fails.
    mode(&h, &f, AiMode::LocalOnly).await;
    let id = ask_aloud(&f, f.speaker, "what is 2 plus 2").await;
    assert!(approve(&h, &f, id)
        .await
        .is_none_or(|view| view.stage == Stage::Cancelled));
    assert_eq!(h.local.asked().len(), 3);
}

mod reading;

#[tokio::test]
async fn parents_see_why_on_device_ai_can_or_cannot_answer() {
    use crate::domain::ai_status::LocalStatus;
    let f = fixture().await;
    // A hub with no on-device AI installed.
    let status = |output: Output| output.settings[0].local_ai_status;
    let none = f
        .hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    assert_eq!(status(none), LocalStatus::None);
    let h = household(&f, Behaviour::Answer).await;
    let ready = settings(&h, &f).await;
    assert_eq!(
        (ready.local_ai_status, ready.local_ai),
        (LocalStatus::Ready, true)
    );
    // The model stops answering: licensed and installed, but not running.
    *h.local.healthy.lock().unwrap() = false;
    h.hub.check_local_ai().await;
    let starting = settings(&h, &f).await;
    assert_eq!(
        (starting.local_ai_status, starting.local_ai),
        (LocalStatus::Starting, false)
    );
    // Without a license that includes On-device AI.
    parent(
        &h,
        &f,
        ParentCommand::InstallLicense {
            device: f.device,
            token: String::new(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        settings(&h, &f).await.local_ai_status,
        LocalStatus::Unlicensed
    );
}

/// A provider that fails as a real one can.
struct Failing(crate::domain::ai_status::ProviderFailure);
#[async_trait]
impl Provider for Failing {
    fn destination(&self, config: &AiConfig) -> Result<String, Error> {
        crate::providers::destination(config)
    }
    async fn answer(
        &self,
        _: AiConfig,
        _: crate::application::provider::ApprovedQuestion<'_>,
    ) -> Result<String, Error> {
        Err(Error::ProviderFailed(self.0))
    }
}

#[tokio::test]
async fn a_provider_failure_tells_the_parent_why_and_cancels_the_question() {
    use crate::domain::ai_status::ProviderFailure;
    let f = fixture().await;
    let hub = Hub::new(
        Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap(),
        Arc::new(Failing(ProviderFailure::KeyRefused)),
    )
    .with_license_authority(testing::authority());
    // No on-device AI here, so the parent's question goes to the provider.
    let refused = hub
        .parent(
            &f.parent,
            ParentCommand::Ask {
                device: f.device,
                text: "Why is the sky blue?".into(),
            },
        )
        .await
        .err()
        .map(|error| error.to_string());
    assert_eq!(
        refused.as_deref(),
        Some(ProviderFailure::KeyRefused.to_string().as_str())
    );
    // The question is cancelled, not left waiting, and nothing is retried.
    let listed = hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    let stages: Vec<_> = listed.turns.iter().map(|view| view.stage).collect();
    assert_eq!(stages, vec![Stage::Cancelled]);
}
