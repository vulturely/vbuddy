//! A parent's request, from the app, to enroll a new voice (docs/fambuddy-architecture.md,
//! "Enrolling a voice from the app"). The hub mutes listening and sends the request in
//! the settings; the agent offers its id to the capture process, the microphone's only
//! owner, which records three phrases and hands back speaker vectors only, never audio.
//! The agent takes each step once per id, only for the open request while a parent's
//! mute holds, and forwards it to the hub; it never retries a submit.
use super::Agent;
use fambuddy::{domain::enrollment as policy, grpc as wire};
use serde_json::{json, Value};
use std::{sync::Arc, time::Instant};

/// What parents read for each fixed reason the capture process may give.
pub(super) fn failure(reason: &str) -> Option<&'static str> {
    match reason {
        "speech" => Some("Not enough clear speech was heard. Try again in a quiet room."),
        "microphone" => Some("The FamBuddy's microphone was busy. Try again in a moment."),
        _ => None,
    }
}

/// The request's id while it is open: waiting or recording, and not past its time by
/// this device's clock either.
pub(super) fn open(
    request: Option<&wire::VoiceEnrollment>,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<String> {
    let request = request?;
    let stage = wire::EnrollmentStage::try_from(request.stage).ok()?;
    let expires = chrono::DateTime::parse_from_rfc3339(&request.expires_at).ok()?;
    (matches!(
        stage,
        wire::EnrollmentStage::Waiting | wire::EnrollmentStage::Recording
    ) && uuid::Uuid::parse_str(&request.id).is_ok_and(|id| !id.is_nil())
        && now < expires)
        .then(|| request.id.clone())
}

/// Speaker vectors from the capture process, as the hub takes them; `None` for any other
/// shape.
pub(super) fn samples(value: &Value) -> Option<Vec<wire::SpeakerSample>> {
    let samples = value
        .as_array()?
        .iter()
        .map(|sample| {
            sample
                .as_array()?
                .iter()
                .map(Value::as_f64)
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?;
    policy::valid_samples(&samples).then(|| {
        samples
            .into_iter()
            .map(|values| wire::SpeakerSample { values })
            .collect()
    })
}

/// The steps this agent already took, so each request is started and answered once.
#[derive(Debug, Default)]
pub(super) struct Answers {
    started: Option<String>,
    answered: Option<String>,
}
impl Answers {
    /// The open request to offer to the capture process, until it was answered.
    pub fn offer(&self, open: Option<&str>) -> Option<String> {
        open.filter(|id| self.answered.as_deref() != Some(*id))
            .map(str::to_owned)
    }
    /// Recording starts once, for the open request.
    pub fn start(&mut self, id: &str, open: Option<&str>) -> bool {
        if open != Some(id)
            || self.started.as_deref() == Some(id)
            || self.answered.as_deref() == Some(id)
        {
            return false;
        }
        self.started = Some(id.to_owned());
        true
    }
    /// The result comes once, for the open request this agent saw start.
    pub fn answer(&mut self, id: &str, open: Option<&str>) -> bool {
        if open != Some(id)
            || self.started.as_deref() != Some(id)
            || self.answered.as_deref() == Some(id)
        {
            return false;
        }
        self.answered = Some(id.to_owned());
        true
    }
}

impl Agent {
    /// The request the capture process may act on now: open, and the hub fresh with a
    /// parent's mute (the hub takes the vectors only while it holds).
    pub(super) fn open_enrollment(&self, now: Instant) -> crate::Result<Option<String>> {
        {
            let bridge = self.bridge.lock().map_err(|_| "Bridge poisoned")?;
            if !bridge.fresh(now) || !bridge.settings.muted {
                return Ok(None);
            }
        }
        let request = self.enrollment.lock().map_err(|_| "Enrollment poisoned")?;
        Ok(open(request.as_ref(), chrono::Utc::now()))
    }
    /// The open request to put in the capture settings.
    pub(super) fn enrollment_offer(&self, now: Instant) -> crate::Result<Option<String>> {
        let open = self.open_enrollment(now)?;
        Ok(self
            .enroll_answers
            .lock()
            .map_err(|_| "Enrollment poisoned")?
            .offer(open.as_deref()))
    }
    /// `enrolling`, `enrolled` or `enroll_failed` from the capture process. A malformed
    /// one is refused (and the agent fails closed); one for a request that is not open,
    /// or a step already taken, is ignored with `ok: false`.
    pub(super) fn enrollment_step(
        self: &Arc<Self>,
        action: &str,
        value: &Value,
    ) -> crate::Result<Value> {
        let id = value["request"].as_str().ok_or("Invalid capture field")?;
        let command = match action {
            "enrolling" => {
                wire::device_command_request::Command::ReportEnrollment(wire::ReportEnrollment {
                    id: id.to_owned(),
                    stage: wire::EnrollmentStage::Recording as i32,
                    message: String::new(),
                })
            }
            "enrolled" => {
                wire::device_command_request::Command::SubmitEnrollment(wire::SubmitEnrollment {
                    id: id.to_owned(),
                    samples: samples(&value["samples"]).ok_or("Invalid enrollment samples")?,
                })
            }
            _ => wire::device_command_request::Command::ReportEnrollment(wire::ReportEnrollment {
                id: id.to_owned(),
                stage: wire::EnrollmentStage::Failed as i32,
                message: value["reason"]
                    .as_str()
                    .and_then(failure)
                    .ok_or("Invalid enrollment reason")?
                    .to_owned(),
            }),
        };
        let open = self.open_enrollment(Instant::now())?;
        let accepted = {
            let mut answers = self
                .enroll_answers
                .lock()
                .map_err(|_| "Enrollment poisoned")?;
            if action == "enrolling" {
                answers.start(id, open.as_deref())
            } else {
                answers.answer(id, open.as_deref())
            }
        };
        if !accepted {
            return Ok(json!({"ok":false}));
        }
        // Taken before it is sent: a lost reply is never sent again.
        if let Err(error) = self.handle.block_on(self.gateway.command(command)) {
            self.fail_closed();
            return Err(error);
        }
        Ok(json!({"ok":true}))
    }
}

#[cfg(test)]
mod tests {
    use super::{failure, open, samples, Answers};
    use fambuddy::grpc as wire;
    use serde_json::json;

    const ID: &str = "4f1c2a3e-8b0d-4a57-9d1e-2b3c4d5e6f70";
    fn request(stage: wire::EnrollmentStage, expires_at: &str) -> wire::VoiceEnrollment {
        wire::VoiceEnrollment {
            id: ID.into(),
            stage: stage as i32,
            message: String::new(),
            expires_at: expires_at.into(),
            speaker: String::new(),
        }
    }
    fn at(time: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(time).unwrap().into()
    }

    #[test]
    fn only_a_waiting_or_recording_request_before_its_time_is_open() {
        let now = at("2026-10-31T12:00:00Z");
        let later = "2026-10-31T12:02:00Z";
        for stage in [
            wire::EnrollmentStage::Waiting,
            wire::EnrollmentStage::Recording,
        ] {
            assert_eq!(open(Some(&request(stage, later)), now).as_deref(), Some(ID));
        }
        for stage in [
            wire::EnrollmentStage::Unspecified,
            wire::EnrollmentStage::Done,
            wire::EnrollmentStage::Failed,
        ] {
            assert_eq!(open(Some(&request(stage, later)), now), None);
        }
        let waiting = wire::EnrollmentStage::Waiting;
        assert_eq!(open(None, now), None);
        assert_eq!(
            open(Some(&request(waiting, "2026-10-31T12:00:00Z")), now),
            None
        );
        assert_eq!(open(Some(&request(waiting, "")), now), None);
        let mut nil = request(waiting, later);
        nil.id = uuid::Uuid::nil().to_string();
        assert_eq!(open(Some(&nil), now), None);
        nil.id = "not-an-id".into();
        assert_eq!(open(Some(&nil), now), None);
    }

    #[test]
    fn a_request_is_started_and_answered_once_and_only_while_open() {
        let mut answers = Answers::default();
        assert_eq!(answers.offer(Some(ID)).as_deref(), Some(ID));
        assert_eq!(answers.offer(None), None);
        // Nothing is answered before it starts, nor for another request.
        assert!(!answers.answer(ID, Some(ID)));
        assert!(!answers.start("other", Some(ID)));
        assert!(!answers.start(ID, None));
        assert!(answers.start(ID, Some(ID)));
        assert!(!answers.start(ID, Some(ID)));
        // Still offered while recording, so the capture process knows it stands.
        assert_eq!(answers.offer(Some(ID)).as_deref(), Some(ID));
        assert!(!answers.answer(ID, None));
        assert!(answers.answer(ID, Some(ID)));
        assert!(!answers.answer(ID, Some(ID)));
        assert!(!answers.start(ID, Some(ID)));
        assert_eq!(answers.offer(Some(ID)), None);
        // A newer request starts afresh.
        assert!(answers.start("newer", Some("newer")));
    }

    #[test]
    fn only_three_to_eight_real_vectors_and_fixed_reasons_are_taken() {
        let good = vec![vec![0.1; 128]; 3];
        let taken = samples(&json!(good)).unwrap();
        assert_eq!(taken.len(), 3);
        assert_eq!(taken[0].values.len(), 128);
        assert_eq!(samples(&json!(vec![vec![0.1; 128]; 8])).unwrap().len(), 8);
        for bad in [
            json!(vec![vec![0.1; 128]; 2]),
            json!(vec![vec![0.1; 128]; 9]),
            json!(vec![vec![0.1; 127]; 3]),
            json!(vec![vec![0.0; 128]; 3]),
            json!([[0.1], "x", []]),
            json!(vec![vec![json!("0.1"); 128]; 3]),
            json!("samples"),
            json!(null),
        ] {
            assert!(samples(&bad).is_none(), "{bad}");
        }
        assert!(failure("speech").is_some_and(|message| message.len() <= 200));
        assert!(failure("microphone").is_some());
        assert_eq!(failure("anything the capture process says"), None);
    }
}
