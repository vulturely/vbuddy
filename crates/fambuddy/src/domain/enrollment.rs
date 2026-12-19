//! A parent's request to enroll a new voice on the device from the app. The device
//! records three phrases and hands back speaker vectors only, never audio. A request is
//! answered once, by its id, before it expires; a newer request replaces it.
use super::{
    asker::{AskerRole, VoiceLabel},
    Error,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// How long the device has to start and finish recording.
pub const ENROLLMENT_SECONDS: i64 = 120;
/// The most voices one device keeps, as for enrollment at the device.
pub const MAX_VOICES: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Waiting for the device to start recording.
    #[default]
    Waiting,
    Recording,
    Done,
    Failed,
}
impl Stage {
    /// The wire number, matching `EnrollmentStage` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::Waiting => 1,
            Self::Recording => 2,
            Self::Done => 3,
            Self::Failed => 4,
        }
    }
    /// What a device may report while recording: recording, or that it could not.
    pub fn from_report(code: i32) -> Result<Self, Error> {
        match code {
            2 => Ok(Self::Recording),
            4 => Ok(Self::Failed),
            _ => Err(Error::Invalid),
        }
    }
}

/// A parent's request and how far it got.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Enrollment {
    pub id: Uuid,
    /// The label the new voice gets.
    pub name: String,
    pub role: AskerRole,
    /// Unix seconds.
    pub expires_at: i64,
    pub stage: Stage,
    /// Why it failed; empty otherwise.
    #[serde(default)]
    pub message: String,
    /// The new voice, once done.
    #[serde(default)]
    pub speaker: Option<Uuid>,
}

const EXPIRED: &str = "The FamBuddy did not record the voice in time. Try again.";
/// The longest failure message a device may report, in characters.
const MAX_MESSAGE: usize = 200;

impl Enrollment {
    /// A new request for a voice with this label.
    pub fn request(name: &str, role: AskerRole, now: i64) -> Result<Self, Error> {
        let label = VoiceLabel::new(name, role)?;
        Ok(Self {
            id: Uuid::new_v4(),
            name: label.name,
            role: label.role,
            expires_at: now + ENROLLMENT_SECONDS,
            stage: Stage::Waiting,
            message: String::new(),
            speaker: None,
        })
    }
    /// Still open for the device: waiting or recording, and not expired.
    pub fn open(&self, now: i64) -> bool {
        matches!(self.stage, Stage::Waiting | Stage::Recording) && now < self.expires_at
    }
    /// The request as parents and the device see it now: an open one past its time
    /// reads as failed.
    #[must_use]
    pub fn as_of(&self, now: i64) -> Self {
        if matches!(self.stage, Stage::Waiting | Stage::Recording) && now >= self.expires_at {
            return Self {
                stage: Stage::Failed,
                message: EXPIRED.into(),
                ..self.clone()
            };
        }
        self.clone()
    }
    /// What the device reports for this request's id while it is open.
    pub fn report(&self, id: Uuid, stage: Stage, message: &str, now: i64) -> Result<Self, Error> {
        if id != self.id || !self.open(now) {
            return Err(Error::Invalid);
        }
        let message = message.trim();
        if message.chars().count() > MAX_MESSAGE || message.chars().any(char::is_control) {
            return Err(Error::Invalid);
        }
        Ok(Self {
            stage,
            message: if stage == Stage::Failed {
                if message.is_empty() {
                    "The FamBuddy could not record the voice. Try again.".into()
                } else {
                    message.into()
                }
            } else {
                String::new()
            },
            ..self.clone()
        })
    }
    /// Done, with the new voice's id, once its samples were accepted.
    #[must_use]
    pub fn done(&self, speaker: Uuid) -> Self {
        Self {
            stage: Stage::Done,
            message: String::new(),
            speaker: Some(speaker),
            ..self.clone()
        }
    }
}

/// Speaker vectors the device recorded: three to eight of 128 finite values with some
/// energy, the same rule as enrollment at the device.
pub fn valid_samples(samples: &[Vec<f64>]) -> bool {
    (3..=8).contains(&samples.len())
        && samples.iter().all(|sample| {
            sample.len() == 128
                && sample.iter().all(|value| value.is_finite())
                && sample.iter().map(|value| value * value).sum::<f64>() >= 0.01
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_answered_once_by_its_id_before_it_expires() {
        let request = Enrollment::request(" Sam ", AskerRole::Child, 1_000).unwrap();
        assert_eq!(
            (request.name.as_str(), request.stage),
            ("Sam", Stage::Waiting)
        );
        assert!(request.open(1_119) && !request.open(1_120));
        let recording = request
            .report(request.id, Stage::Recording, "", 1_010)
            .unwrap();
        assert_eq!(recording.stage, Stage::Recording);
        // Another id, or after the time, is refused.
        assert!(recording
            .report(Uuid::new_v4(), Stage::Failed, "", 1_010)
            .is_err());
        assert!(recording
            .report(request.id, Stage::Failed, "", 1_200)
            .is_err());
        let failed = recording
            .report(request.id, Stage::Failed, "Too noisy.", 1_020)
            .unwrap();
        assert_eq!(
            (failed.stage, failed.message.as_str()),
            (Stage::Failed, "Too noisy.")
        );
        assert!(!failed.open(1_020));
        let speaker = Uuid::new_v4();
        assert_eq!(recording.done(speaker).speaker, Some(speaker));
    }

    #[test]
    fn an_open_request_past_its_time_reads_as_failed() {
        let request = Enrollment::request("Mum", AskerRole::Parent, 0).unwrap();
        assert_eq!(request.as_of(10), request);
        let late = request.as_of(ENROLLMENT_SECONDS);
        assert_eq!(
            (late.stage, late.message.as_str()),
            (Stage::Failed, EXPIRED)
        );
        let done = request.done(Uuid::new_v4());
        assert_eq!(done.as_of(ENROLLMENT_SECONDS * 2), done);
    }

    #[test]
    fn labels_reports_and_samples_are_checked() {
        assert!(Enrollment::request("", AskerRole::Child, 0).is_err());
        let request = Enrollment::request("Sam", AskerRole::Child, 0).unwrap();
        assert!(request
            .report(request.id, Stage::Recording, &"x".repeat(201), 1)
            .is_err());
        assert!(request
            .report(request.id, Stage::Failed, "line\nbreak", 1)
            .is_err());
        assert_eq!(
            request
                .report(request.id, Stage::Failed, " ", 1)
                .unwrap()
                .message,
            "The FamBuddy could not record the voice. Try again."
        );
        assert!(Stage::from_report(Stage::Done.code()).is_err());
        assert!(Stage::from_report(Stage::Waiting.code()).is_err());
        let good = vec![vec![0.1; 128]; 3];
        assert!(valid_samples(&good));
        assert!(!valid_samples(&good[..2]));
        assert!(!valid_samples(&vec![vec![0.1; 128]; 9]));
        assert!(!valid_samples(&[
            vec![0.1; 127],
            vec![0.1; 128],
            vec![0.1; 128]
        ]));
        assert!(!valid_samples(&vec![vec![0.0; 128]; 3]));
        assert!(!valid_samples(&[
            vec![f64::NAN; 128],
            vec![0.1; 128],
            vec![0.1; 128]
        ]));
    }
}
