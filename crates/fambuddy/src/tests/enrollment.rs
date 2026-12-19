//! Enrolling a voice when a parent asks from the app (docs/fambuddy-architecture.md).
use super::{fixture, store, Fixture};
use crate::{
    domain::{
        asker::AskerRole,
        buddy::Role,
        enrollment::{Enrollment, Stage},
        Error,
    },
    protocol::{DeviceCommand, Output, ParentCommand},
};
use rusqlite::params;
use uuid::Uuid;

fn ask(f: &Fixture, name: &str) -> ParentCommand {
    ParentCommand::EnrollVoice {
        device: f.device,
        name: name.into(),
        role: AskerRole::Child,
    }
}
fn voice() -> Vec<Vec<f64>> {
    vec![vec![0.2; 128]; 3]
}
fn request(output: Output) -> Enrollment {
    output.settings[0].enrollment.clone().unwrap()
}
fn message<T>(result: Result<T, Error>) -> Option<String> {
    result.err().map(|error| error.to_string())
}

#[tokio::test]
async fn a_parent_asks_and_the_device_records_a_labelled_voice() {
    let f = fixture().await;
    let asked = f.hub.parent(&f.parent, ask(&f, " Sam ")).await.unwrap();
    // Listening is muted so the microphone is free for recording.
    assert!(asked.settings[0].muted);
    let waiting = request(asked);
    assert_eq!(
        (waiting.stage, waiting.name.as_str()),
        (Stage::Waiting, "Sam")
    );
    // The device sees the request in its own settings.
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(
        polled.settings[0].enrollment.as_ref().map(|e| e.id),
        Some(waiting.id)
    );
    let recording = f
        .hub
        .device(
            &f.token,
            DeviceCommand::ReportEnrollment {
                id: waiting.id,
                stage: Stage::Recording,
                message: String::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        recording.settings[0].enrollment.as_ref().unwrap().stage,
        Stage::Recording
    );
    let done = f
        .hub
        .device(
            &f.token,
            DeviceCommand::SubmitEnrollment {
                id: waiting.id,
                samples: voice(),
            },
        )
        .await
        .unwrap();
    let done = done.settings[0].enrollment.clone().unwrap();
    assert_eq!(done.stage, Stage::Done);
    let speaker = done.speaker.unwrap();
    // Parents see the new voice with its label, and the device can load it.
    let listed = f
        .hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    let label = listed
        .voice_labels
        .iter()
        .find(|l| l.speaker == speaker)
        .unwrap();
    assert_eq!((label.name.as_str(), label.role), ("Sam", AskerRole::Child));
    let voices = f
        .hub
        .device(&f.token, DeviceCommand::Voices {})
        .await
        .unwrap();
    assert!(voices.voices.iter().any(|v| v.id == speaker));
    // The request is answered once.
    assert_eq!(
        message(
            f.hub
                .device(
                    &f.token,
                    DeviceCommand::SubmitEnrollment {
                        id: waiting.id,
                        samples: voice(),
                    },
                )
                .await
        ),
        Some(Error::Invalid.to_string())
    );
}

#[tokio::test]
async fn only_the_open_request_while_muted_with_real_voices_is_accepted() {
    let f = fixture().await;
    let waiting = request(f.hub.parent(&f.parent, ask(&f, "Sam")).await.unwrap());
    let submit = |id, samples| DeviceCommand::SubmitEnrollment { id, samples };
    let invalid = Some(Error::Invalid.to_string());
    for (id, samples) in [
        (Uuid::new_v4(), voice()),
        (waiting.id, vec![vec![0.2; 128]; 2]),
        (waiting.id, vec![vec![0.0; 128]; 3]),
        (waiting.id, vec![vec![0.2; 64]; 3]),
    ] {
        assert_eq!(
            message(f.hub.device(&f.token, submit(id, samples)).await),
            invalid
        );
    }
    // A parent who lets it listen again closes the window for samples.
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
    assert_eq!(
        message(f.hub.device(&f.token, submit(waiting.id, voice())).await),
        invalid
    );
    // A newer request replaces the old one.
    let newer = request(f.hub.parent(&f.parent, ask(&f, "Jo")).await.unwrap());
    assert_ne!(newer.id, waiting.id);
    assert_eq!(
        message(f.hub.device(&f.token, submit(waiting.id, voice())).await),
        invalid
    );
    // The device can say it could not record; that ends the request.
    let failed = f
        .hub
        .device(
            &f.token,
            DeviceCommand::ReportEnrollment {
                id: newer.id,
                stage: Stage::Failed,
                message: "It was too noisy.".into(),
            },
        )
        .await
        .unwrap();
    let failed = failed.settings[0].enrollment.clone().unwrap();
    assert_eq!(
        (failed.stage, failed.message.as_str()),
        (Stage::Failed, "It was too noisy.")
    );
    assert_eq!(
        message(f.hub.device(&f.token, submit(newer.id, voice())).await),
        invalid
    );
}

#[tokio::test]
async fn a_request_expires_labels_are_checked_and_voices_are_limited() {
    let f = fixture().await;
    let invalid = Some(Error::Invalid.to_string());
    assert_eq!(
        message(f.hub.parent(&f.parent, ask(&f, "  ")).await),
        invalid
    );
    let waiting = request(f.hub.parent(&f.parent, ask(&f, "Sam")).await.unwrap());
    {
        let store = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
        let late = Enrollment {
            expires_at: 1,
            ..waiting.clone()
        };
        store
            .db
            .execute(
                "UPDATE devices SET enrollment=?2 WHERE id=?1",
                params![f.device.to_string(), serde_json::to_string(&late).unwrap()],
            )
            .unwrap();
    }
    let listed = f
        .hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    assert_eq!(
        listed.settings[0].enrollment.as_ref().unwrap().stage,
        Stage::Failed
    );
    assert_eq!(
        message(
            f.hub
                .device(
                    &f.token,
                    DeviceCommand::SubmitEnrollment {
                        id: waiting.id,
                        samples: voice(),
                    },
                )
                .await
        ),
        invalid
    );
    // Eight voices at most: the fixture has two, so six more fill it.
    {
        let store = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
        for _ in 0..6 {
            store
                .db
                .execute(
                    "INSERT INTO speakers(id,device,samples) VALUES(?1,?2,'[]')",
                    params![Uuid::new_v4().to_string(), f.device.to_string()],
                )
                .unwrap();
        }
    }
    assert_eq!(
        message(f.hub.parent(&f.parent, ask(&f, "Ninth")).await),
        Some(Error::VoicesFull.to_string())
    );
    // A Sibling has no microphone to record with.
    let sibling = f.hub.clone().with_role(Role::Sibling);
    assert_eq!(
        message(sibling.parent(&f.parent, ask(&f, "Sam")).await),
        Some(Error::Sibling.to_string())
    );
}
