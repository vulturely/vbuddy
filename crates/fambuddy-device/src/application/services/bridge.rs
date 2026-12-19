use crate::application::ports::runtime::{Notice, Output, Settings, Speaker, FRESHNESS};
use std::time::Instant;
use uuid::Uuid;

pub struct Bridge {
    pub settings: Settings,
    pub voices: Vec<Speaker>,
    pub talk: Option<String>,
    pub camera_session: Option<String>,
    pub authorized_playback: Option<String>,
    pub speaking: bool,
    /// Muted at the Buddy's own screen; a parent's mute is `settings.muted`.
    pub screen_muted: bool,
    authenticated: bool,
    seen: Option<Instant>,
    paired_seen: bool,
    feedback: bool,
}
impl Bridge {
    pub fn new(feedback: bool) -> Self {
        Self {
            settings: Settings {
                device: String::new(),
                wake_word: "hey buddy".into(),
                muted: true,
                camera_enabled: false,
                captions_enabled: false,
                screen_pin_set: false,
                on_device_ai: false,
                updates: Default::default(),
            },
            voices: vec![],
            talk: None,
            camera_session: None,
            authorized_playback: None,
            speaking: false,
            screen_muted: false,
            authenticated: false,
            seen: None,
            paired_seen: false,
            feedback,
        }
    }
    pub fn fresh(&self, now: Instant) -> bool {
        self.authenticated
            && self
                .seen
                .is_some_and(|seen| now.saturating_duration_since(seen) < FRESHNESS)
    }
    /// Listening is off when a parent or the screen muted it.
    pub fn muted(&self) -> bool {
        self.settings.muted || self.screen_muted
    }
    pub fn capture_allowed(&self, now: Instant) -> bool {
        self.fresh(now) && !self.muted() && !self.speaking
    }
    pub fn receive(&mut self, mut output: Output, now: Instant) -> crate::Result<Option<Notice>> {
        if output.settings.len() != 1 {
            self.fail_closed();
            return Err("Invalid authenticated snapshot".into());
        }
        let settings = output.settings.remove(0);
        if Uuid::parse_str(&settings.device).map_or(true, |id| id.is_nil())
            || settings.wake_word.trim().is_empty()
        {
            self.fail_closed();
            return Err("Invalid authenticated device".into());
        }
        self.settings = settings;
        self.voices = output.voices;
        self.talk = output.talk;
        self.camera_session = output
            .camera_session
            .filter(|session| self.talk.as_ref() == Some(session));
        self.authorized_playback = output.authorized_playback;
        self.authenticated = true;
        self.seen = Some(now);
        if !self.paired_seen {
            self.paired_seen = true;
            if self.feedback
                && !self.speaking
                && self.talk.is_none()
                && self.authorized_playback.is_none()
                && output.playback.is_none()
            {
                self.speaking = true;
                return Ok(Some(Notice::Paired));
            }
        }
        Ok(None)
    }
    pub fn wake(&mut self, speaker: &str, now: Instant) -> bool {
        if !self.capture_allowed(now)
            || self.talk.is_some()
            || self.authorized_playback.is_some()
            || !self.known_speaker(speaker)
        {
            return false;
        }
        self.speaking = self.feedback;
        true
    }
    pub fn notice_allowed(&self, notice: Notice, now: Instant) -> bool {
        self.fresh(now)
            && self.speaking
            && self.talk.is_none()
            && self.authorized_playback.is_none()
            && (notice == Notice::Paired || !self.muted())
    }
    pub fn speech_finished(&mut self) {
        self.speaking = false;
    }
    pub fn fail_closed(&mut self) {
        self.authenticated = false;
        self.seen = None;
        self.settings.muted = true;
        self.talk = None;
        self.camera_session = None;
        self.authorized_playback = None;
        self.voices.clear();
    }
    /// An enrolled voice, or speech whose voice matched none clearly: the hub treats that
    /// speaker as a child, so it can ask but never as a parent.
    pub fn known_speaker(&self, id: &str) -> bool {
        id == super::capture::UNRECOGNIZED || self.voices.iter().any(|speaker| speaker.id == id)
    }
}

#[cfg(all(feature = "linux", target_os = "linux"))]
pub mod linux;
