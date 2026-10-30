use super::*;
use crate::application::ports::credentials::CredentialRepository;
use crate::domain::simulator::Simulator;
use crate::{
    application::services::gateway::endpoint_config, domain::credentials::DeviceCredential,
    proto::v1 as p, storage::file_credentials::FileCredentialRepository,
};
use chrono::Utc;
use uuid::Uuid;

fn session() -> DeviceSession {
    DeviceSession {
        credential: DeviceCredential {
            device: Uuid::new_v4().to_string(),
            token: "credential".into(),
        },
        simulator: Simulator::default(),
    }
}

fn command(session: &DeviceSession) -> p::FamBudCommand {
    p::FamBudCommand {
        command_id: Uuid::new_v4().to_string(),
        target: session.credential.device.clone(),
        nonce: Uuid::new_v4().to_string(),
        expires_at: (Utc::now() + chrono::Duration::minutes(1)).to_rfc3339(),
        state: "running".into(),
        session_id: Uuid::new_v4().to_string(),
        position: 1,
        prompt: "Spell fruit.\u{1b}".into(),
        protocol_version: 1,
    }
}

#[test]
fn answers_require_live_commands_and_generate_distinct_event_ids() {
    let mut session = session();
    assert_eq!(
        session
            .prepare_answer("apple".into(), Utc::now())
            .unwrap()
            .unwrap_err(),
        Event::NoActivePrompt
    );
    let command = command(&session);
    session.receive(command.clone()).unwrap();
    let first = session
        .prepare_answer("apple".into(), Utc::now())
        .unwrap()
        .unwrap();
    let second = session
        .prepare_answer("apple".into(), Utc::now())
        .unwrap()
        .unwrap();
    assert_eq!(first.command_id, command.command_id);
    assert_eq!(first.nonce, command.nonce);
    assert_eq!(first.position, 1);
    assert_eq!(first.answer, "apple");
    assert_ne!(first.event_id, second.event_id);
    assert_eq!(
        session
            .prepare_answer("apple".into(), Utc::now() + chrono::Duration::minutes(2))
            .unwrap()
            .unwrap_err(),
        Event::Expired
    );
    assert!(session.simulator.current.is_none());
}

#[test]
fn answer_events_preserve_learning_prompt_completion_and_replay_order() {
    let mut session = session();
    let command = command(&session);
    session.receive(command.clone()).unwrap();
    let mut next = command.clone();
    next.position = 2;
    let mut events = Vec::new();
    session
        .accept_answer(
            p::AnswerRobotResponse {
                event_id: "event-1".into(),
                result: "correct".into(),
                command: Some(next.clone()),
            },
            |event| events.push(event),
        )
        .unwrap();
    assert_eq!(
        events,
        vec![
            Event::Learning {
                event: "event-1".into(),
                result: "correct".into()
            },
            Event::Prompt("Spell fruit.".into())
        ]
    );
    events.clear();
    next.state = "succeeded".into();
    next.prompt.clear();
    session
        .accept_answer(
            p::AnswerRobotResponse {
                event_id: "event-2".into(),
                result: "correct".into(),
                command: Some(next),
            },
            |event| events.push(event),
        )
        .unwrap();
    assert_eq!(
        events,
        vec![
            Event::Learning {
                event: "event-2".into(),
                result: "correct".into()
            },
            Event::Completed
        ]
    );
    assert!(session.receive(command).is_err());
}

#[test]
fn stop_clears_display_and_allows_authoritative_resume() {
    let mut session = session();
    let command = command(&session);
    session.receive(command.clone()).unwrap();
    assert_eq!(session.stop(), Some(Event::Stopped));
    assert_eq!(session.stop(), None);
    assert!(session.receive(command).unwrap());
}

#[tokio::test]
async fn service_refuses_existing_credentials_before_pairing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("credential");
    let repository = FileCredentialRepository;
    let credential = DeviceCredential {
        device: "device".into(),
        token: "credential".into(),
    };
    repository.save_new(&path, &credential).unwrap();
    let mut service = SimulatorService::new("http://127.0.0.1:1", repository).unwrap();
    let error = service
        .pair("one-use-token".into(), &path, "simulator".into())
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Credential file already exists; choose a new file."
    );
    assert_eq!(service.start(&path).unwrap().credential, credential);
}

#[test]
fn endpoint_rejects_remote_plaintext_and_preserves_loopback_and_tls() {
    for url in ["http://example.com:50051", "ftp://localhost", "not a URL"] {
        assert!(endpoint_config(url).is_err());
    }
    for url in [
        "http://localhost:50051",
        "http://127.0.0.1:50051",
        "http://[::1]:50051",
        "https://example.com:50051",
    ] {
        assert!(endpoint_config(url).is_ok());
    }
}
