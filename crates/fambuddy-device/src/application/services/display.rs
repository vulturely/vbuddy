//! Ephemeral conversation projection populated only by accepted/authorized events.
use crate::domain::display::{
    DisplayState, Message, Role, Snapshot, MAX_MESSAGES, MAX_SNAPSHOT_BYTES, MAX_TEXT_BYTES,
};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub struct ViewerContent {
    assets: std::sync::Arc<dyn crate::application::ports::display::AssetRepository>,
}
impl ViewerContent {
    pub fn new(
        assets: std::sync::Arc<dyn crate::application::ports::display::AssetRepository>,
    ) -> Self {
        Self { assets }
    }
    pub fn asset(
        &self,
        path: &str,
    ) -> crate::Result<Option<crate::application::ports::display::Asset>> {
        if path.is_empty()
            || path.starts_with('/')
            || path.contains(['\\', '\0'])
            || path.split('/').any(|part| part == "..")
        {
            return Ok(None);
        }
        self.assets.read(path)
    }
}

pub struct DisplaySession {
    enabled: bool,
    value: Snapshot,
    updated: Instant,
    active: bool,
    paired: bool,
    captions: bool,
}

impl DisplaySession {
    pub fn new(enabled: bool, now: Instant) -> Self {
        Self {
            enabled,
            value: Snapshot::empty(DisplayState::Idle),
            updated: now,
            active: false,
            paired: false,
            captions: true,
        }
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn paired(&self) -> bool {
        self.paired
    }
    pub fn state(&self) -> DisplayState {
        self.value.state
    }
    /// Without captions the screen shows status only; switching them off clears any text.
    pub fn captions(&mut self, enabled: bool) {
        if !enabled {
            self.value.messages.clear();
        }
        self.captions = enabled;
    }
    fn append(&mut self, role: Role, text: &str, now: Instant) -> bool {
        if !self.enabled || text.trim().is_empty() || text.len() > MAX_TEXT_BYTES {
            return false;
        }
        if self.captions {
            self.value.messages.push(Message {
                id: Uuid::new_v4().to_string(),
                role,
                text: text.into(),
            });
            if self.value.messages.len() > MAX_MESSAGES {
                self.value.messages.remove(0);
            }
        }
        self.updated = now;
        true
    }
    pub fn accepted(&mut self, text: &str, now: Instant) {
        if self.append(Role::User, text, now) && !self.active {
            self.value.state = DisplayState::Waiting;
        }
    }
    pub fn listening(&mut self, now: Instant) {
        if self.enabled {
            self.value.state = DisplayState::Listening;
            self.updated = now;
        }
    }
    pub fn speech_started(&mut self, text: &str, paired: bool, now: Instant) {
        if paired {
            self.value.messages.clear();
        }
        if self.append(Role::Buddy, text, now) {
            self.active = true;
            self.paired = paired;
            self.value.state = DisplayState::Speaking;
        }
    }
    pub fn speech_finished(&mut self, now: Instant) {
        if self.paired {
            self.value.messages.clear();
        }
        self.active = false;
        self.paired = false;
        self.value.state = DisplayState::Idle;
        self.updated = now;
    }
    pub fn clear(&mut self, state: DisplayState, now: Instant) {
        self.value = Snapshot::empty(state);
        self.active = false;
        self.paired = false;
        self.updated = now;
    }
    pub fn snapshot(&mut self, now: Instant) -> Snapshot {
        if !self.enabled {
            return Snapshot::empty(DisplayState::Idle);
        }
        if !self.active && now.saturating_duration_since(self.updated) >= Duration::from_secs(20) {
            self.clear(DisplayState::Idle, now);
        }
        let mut value = self.value.clone();
        while serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() + 1 > MAX_SNAPSHOT_BYTES)
            && !value.messages.is_empty()
        {
            value.messages.remove(0);
        }
        value
    }
}
