use super::{feedback::FeedbackState, DeviceCapabilities, Feedback};
use crate::protocol::{DeviceCommand, Settings, Speaker};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Output from a trusted on-device recognizer, never a remote speech service.
pub struct LocalRecognition {
    pub text: String,
    pub speaker: Option<Uuid>,
    pub confidence: f32,
    pub ambiguous_speaker: bool,
}

/// Platform-independent capture eligibility and wake-phrase state.
/// The native adapter owns microphone I/O, model execution and local playback.
pub struct DeviceRuntime {
    device: Uuid,
    capabilities: DeviceCapabilities,
    settings: Option<(Settings, Instant)>,
    active: bool,
    follow_up: Option<(Uuid, Instant)>,
    feedback: FeedbackState,
}

impl DeviceRuntime {
    pub fn new(device: Uuid) -> Self {
        Self {
            device,
            capabilities: DeviceCapabilities::default(),
            settings: None,
            active: false,
            follow_up: None,
            feedback: FeedbackState::default(),
        }
    }

    /// Called on permission loss, suspension, screen lock or adapter failure.
    pub fn deactivate(&mut self) {
        self.close_capture();
        self.capabilities = DeviceCapabilities::default();
        self.feedback.clear_pending();
    }

    fn close_capture(&mut self) {
        self.active = false;
        self.follow_up = None;
        self.settings = None;
        self.feedback.clear_listening();
    }

    pub fn activate(&mut self, capabilities: DeviceCapabilities) {
        self.deactivate();
        self.capabilities = capabilities;
        self.active = self.capabilities.can_listen();
    }

    /// The native adapter must supply settings only from its authenticated gateway.
    pub fn update_settings(&mut self, settings: Settings, now: Instant) {
        if settings.device != self.device {
            self.deactivate();
            return;
        }
        if settings.muted {
            self.close_capture();
            self.feedback.paired(now, self.capabilities.local_playback);
            return;
        }
        if self
            .settings
            .as_ref()
            .is_some_and(|(old, _)| old.wake_word != settings.wake_word)
        {
            self.follow_up = None;
            self.feedback.clear_listening();
        }
        self.settings = Some((settings, now));
        self.feedback.paired(now, self.capabilities.local_playback);
    }

    /// Disabling feedback discards pending speech and never replays pairing on enable.
    pub fn set_feedback_enabled(&mut self, enabled: bool) {
        self.feedback.set_enabled(enabled);
    }

    /// Consume bounded, fresh feedback using the native host's local playback engine.
    /// Callers must keep their existing capture/playback exclusion and privacy gates.
    pub fn take_feedback(&mut self, now: Instant) -> Option<Feedback> {
        self.feedback
            .take(now, self.capabilities.local_playback, self.may_capture(now))
    }

    pub fn may_capture(&self, now: Instant) -> bool {
        self.active
            && self.capabilities.can_listen()
            && self.settings.as_ref().is_some_and(|(settings, seen)| {
                !settings.muted && now.saturating_duration_since(*seen) < Duration::from_secs(2)
            })
    }

    /// Invalid or unknown local speech also cancels a pending wake-only session.
    pub fn vosk_question(
        &mut self,
        result: &[u8],
        enrolled: &[Speaker],
        now: Instant,
    ) -> Option<DeviceCommand> {
        let Some(recognition) = super::recognize_vosk(result, enrolled) else {
            self.follow_up = None;
            self.feedback.clear_listening();
            return None;
        };
        self.question(recognition, now)
    }

    pub fn question(&mut self, input: LocalRecognition, now: Instant) -> Option<DeviceCommand> {
        if input.text.len() > 8192
            || !self.may_capture(now)
            || input.ambiguous_speaker
            || !input.confidence.is_finite()
            || input.confidence < 0.7
        {
            self.follow_up = None;
            self.feedback.clear_listening();
            return None;
        }
        let Some(speaker) = input.speaker.filter(|id| !id.is_nil()) else {
            self.follow_up = None;
            self.feedback.clear_listening();
            return None;
        };
        let (settings, _) = self.settings.as_ref()?;
        let text = input.text.to_lowercase();
        let words: Vec<_> = text.split_whitespace().collect();
        let wake: Vec<_> = settings.wake_word.split_whitespace().collect();
        let wake_prefix = !wake.is_empty() && words.starts_with(&wake);
        let question = if wake_prefix {
            words[wake.len()..].join(" ")
        } else if self
            .follow_up
            .is_some_and(|(owner, expiry)| owner == speaker && now < expiry)
        {
            words.join(" ")
        } else {
            self.follow_up = None;
            self.feedback.clear_listening();
            return None;
        };
        if question.is_empty() {
            self.follow_up = Some((speaker, now + Duration::from_secs(8)));
            if wake_prefix {
                self.feedback.listening(now);
            }
            return None;
        }
        self.follow_up = None;
        if question.len() > 8000 {
            self.feedback.clear_listening();
            return None;
        }
        if wake_prefix {
            self.feedback.listening(now);
        }
        Some(DeviceCommand::Submit {
            speaker,
            turn: Uuid::new_v4(),
            session: Uuid::new_v4(),
            text: question,
        })
    }
}
