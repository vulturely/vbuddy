//! Homework drafts written by the on-device AI for a parent: only with a licensed, healthy
//! model, only for the parent's own device, held to the schema, and refused (so the app
//! can use the cloud) whenever the device cannot write one.
use super::{fixture, Fixture};
use crate::{
    application::{
        ports::local_ai::{LocalAi, LocalPrompt},
        Hub,
    },
    domain::{
        homework::{Request, MAX_TOKENS, PROMPT},
        license::{self, testing},
        Error,
    },
    protocol::ParentCommand,
    storage::Store,
};
use async_trait::async_trait;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

/// An on-device model that answers every homework request with `reply`.
struct Writer {
    reply: Mutex<Result<String, Error>>,
    healthy: bool,
    asked: Mutex<Vec<(String, bool)>>,
    slow: bool,
}
#[async_trait]
impl LocalAi for Writer {
    async fn reply(&self, prompt: LocalPrompt<'_>) -> Result<String, Error> {
        assert_eq!((prompt.system, prompt.max_tokens), (PROMPT, MAX_TOKENS));
        self.asked
            .lock()
            .unwrap()
            .push((prompt.question.to_owned(), prompt.format.is_some()));
        if self.slow {
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
        match &*self.reply.lock().unwrap() {
            Ok(reply) => Ok(reply.clone()),
            Err(_) => Err(Error::Provider),
        }
    }
    async fn healthy(&self) -> bool {
        self.healthy
    }
}
fn writer(reply: Result<&str, Error>, healthy: bool, slow: bool) -> Arc<Writer> {
    Arc::new(Writer {
        reply: Mutex::new(reply.map(str::to_owned)),
        healthy,
        asked: Mutex::new(vec![]),
        slow,
    })
}

async fn hub(f: &Fixture, ai: Arc<Writer>, licensed: bool) -> Hub {
    let hub = Hub::new(
        Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap(),
        f.provider.clone(),
    )
    .with_license_authority(testing::authority())
    .with_local_ai(ai)
    .with_local_budget(Duration::from_millis(300));
    hub.check_local_ai().await;
    // The fixture licenses everything; without On-device AI only remote access is left.
    hub.parent(
        &f.parent,
        ParentCommand::InstallLicense {
            device: f.device,
            token: testing::token(&[if licensed {
                license::ON_DEVICE_AI
            } else {
                license::REMOTE_ACCESS
            }]),
        },
    )
    .await
    .unwrap();
    hub
}
fn request(count: u32) -> Request {
    Request {
        subject: "Math".into(),
        topic: "Fractions".into(),
        context: String::new(),
        grade: String::new(),
        question_count: count,
    }
}
const REPLY: &str =
    r#"{"title": "Fractions", "questions": [{"question": "1/2 + 1/2?", "answer": "1"}]}"#;

#[tokio::test]
async fn a_licensed_device_writes_a_draft_held_to_the_schema() {
    let f = fixture().await;
    let ai = writer(Ok(REPLY), true, false);
    let hub = hub(&f, ai.clone(), true).await;
    let draft = hub
        .generate_homework(&f.parent, f.device, request(3))
        .await
        .unwrap();
    assert_eq!(draft.title, "Fractions");
    assert_eq!(draft.questions.len(), 1);
    let asked = ai.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].0.contains("Subject: Math") && asked[0].1);
}

#[tokio::test]
async fn without_a_license_a_healthy_model_or_a_usable_reply_there_is_no_draft() {
    let f = fixture().await;
    for (case, (ai, licensed)) in [
        (writer(Ok(REPLY), true, false), false),
        (writer(Ok(REPLY), false, false), true),
        (writer(Ok("not json"), true, false), true),
        (writer(Err(Error::Provider), true, false), true),
        (writer(Ok(REPLY), true, true), true),
    ]
    .into_iter()
    .enumerate()
    {
        let hub = hub(&f, ai, licensed).await;
        let result = hub.generate_homework(&f.parent, f.device, request(3)).await;
        assert!(
            matches!(result, Err(Error::Provider)),
            "case {case}: {result:?}"
        );
    }
}

#[tokio::test]
async fn only_a_parent_of_the_device_may_ask_and_only_for_a_sensible_request() {
    let f = fixture().await;
    let ai = writer(Ok(REPLY), true, false);
    let hub = hub(&f, ai.clone(), true).await;
    assert!(matches!(
        hub.generate_homework(&f.parent, f.device, request(0)).await,
        Err(Error::Invalid)
    ));
    assert!(hub
        .generate_homework("not-a-parent", f.device, request(3))
        .await
        .is_err());
    assert!(hub
        .generate_homework(&f.parent, uuid::Uuid::new_v4(), request(3))
        .await
        .is_err());
    assert!(ai.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn homework_never_waits_for_a_busy_model() {
    let f = fixture().await;
    let ai = writer(Ok(REPLY), true, true);
    let hub = Arc::new(hub(&f, ai.clone(), true).await);
    let first = {
        let (hub, parent, device) = (hub.clone(), f.parent.clone(), f.device);
        tokio::spawn(async move { hub.generate_homework(&parent, device, request(3)).await })
    };
    // Let the first request take the model's turn.
    while ai.asked.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(matches!(
        hub.generate_homework(&f.parent, f.device, request(3)).await,
        Err(Error::Provider)
    ));
    assert_eq!(
        ai.asked.lock().unwrap().len(),
        1,
        "the second was refused at once"
    );
    assert!(
        first.await.unwrap().is_err(),
        "the slow one ran out of time"
    );
}

/// Away from home, homework comes through the relay with the same checks as at home.
#[cfg(feature = "remote-relay")]
#[tokio::test]
async fn a_paired_parent_gets_homework_through_the_relay() {
    use super::remote::{open, pair};
    use crate::relay::dispatch;
    use serde_json::json;
    let f = fixture().await;
    let hub = Hub::new(
        Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap(),
        f.provider.clone(),
    )
    .with_license_authority(testing::authority())
    .with_local_ai(writer(Ok(REPLY), true, false))
    .with_local_budget(Duration::from_millis(300))
    .with_relay("https://vulture.example".into())
    .unwrap();
    hub.check_local_ai().await;
    hub.parent(
        &f.parent,
        ParentCommand::InstallLicense {
            device: f.device,
            token: testing::token(&[license::ON_DEVICE_AI, license::REMOTE_ACCESS]),
        },
    )
    .await
    .unwrap();
    let mut paired = pair(&hub, &f.parent, f.device).await;
    let family = paired.binding.family;
    let ask = |device: uuid::Uuid, command: serde_json::Value| {
        json!({
            "token": f.parent,
            "command": command,
            "homework": {"device": device, "subject": "Math", "topic": "Fractions", "question_count": 3},
        })
    };
    let list = json!({"action": "list", "family": family});
    let (parent, request) = open(&hub, &mut paired, ask(f.device, list.clone())).await;
    let draft = dispatch::homework(&hub, parent, &paired.binding, request)
        .await
        .unwrap();
    assert_eq!(draft.title, "Fractions");
    // The reply the parent app reads.
    assert_eq!(
        serde_json::to_value(&draft).unwrap()["questions"][0],
        json!({"question": "1/2 + 1/2?", "answer": "1"})
    );
    // Only for the bound device, with a list of the bound family as its command.
    for payload in [
        ask(uuid::Uuid::new_v4(), list.clone()),
        ask(
            f.device,
            json!({"action": "list", "family": uuid::Uuid::new_v4()}),
        ),
        ask(f.device, json!({"action": "logout"})),
    ] {
        let (parent, request) = open(&hub, &mut paired, payload).await;
        assert!(matches!(
            dispatch::homework(&hub, parent, &paired.binding, request).await,
            Err(Error::Forbidden)
        ));
    }
    // A homework request never runs as an ordinary command.
    let (parent, request) = open(&hub, &mut paired, ask(f.device, list)).await;
    assert!(matches!(
        dispatch::execute(&hub, parent, &paired.binding, request).await,
        Err(Error::Invalid)
    ));
    // Anything else in the homework request is refused when it is read.
    let (parent, envelope) = {
        let mut bad = json!({"token": f.parent, "command": {"action": "list", "family": family}});
        bad["homework"] = json!({"device": f.device, "subject": "M", "topic": "T", "question_count": 1, "prompt": "x"});
        let ciphertext = super::remote::seal(&mut paired, bad);
        hub.open_remote(paired.binding.channel, &ciphertext)
            .await
            .unwrap()
    };
    let _ = parent;
    assert!(serde_json::from_value::<dispatch::RemoteRequest>(envelope.payload).is_err());
}
