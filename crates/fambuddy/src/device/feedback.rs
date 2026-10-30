use std::time::{Duration, Instant};

/// Fixed, local-only feedback for a native adapter's existing playback engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feedback {
    Paired,
    Listening,
}

impl Feedback {
    pub fn phrase(self) -> &'static str {
        match self {
            Self::Paired => "I am paired",
            Self::Listening => "I am listening now",
        }
    }
}

/// At most one event of each kind can await playback. No transcript is retained.
pub(super) struct FeedbackState {
    enabled: bool,
    paired_seen: bool,
    paired: Option<Instant>,
    listening: Option<Instant>,
}

impl Default for FeedbackState {
    fn default() -> Self {
        Self {
            enabled: true,
            paired_seen: false,
            paired: None,
            listening: None,
        }
    }
}

impl FeedbackState {
    pub(super) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.clear_pending();
        }
    }

    pub(super) fn paired(&mut self, now: Instant, local_playback: bool) {
        if !self.paired_seen {
            // Pairing belongs to the first authenticated connection, never a later retry.
            self.paired_seen = true;
            if self.enabled && local_playback {
                self.paired = Some(now);
            }
        }
    }

    pub(super) fn listening(&mut self, now: Instant) {
        if self.enabled {
            self.listening = Some(now);
        }
    }

    pub(super) fn clear_pending(&mut self) {
        self.paired = None;
        self.clear_listening();
    }

    pub(super) fn clear_listening(&mut self) {
        self.listening = None;
    }

    pub(super) fn take(
        &mut self,
        now: Instant,
        local_playback: bool,
        may_capture: bool,
    ) -> Option<Feedback> {
        if !self.enabled || !local_playback {
            self.clear_pending();
            return None;
        }
        let fresh = |seen: Instant| now.saturating_duration_since(seen) < Duration::from_secs(2);
        self.paired = self.paired.filter(|seen| fresh(*seen));
        self.listening = self.listening.filter(|seen| may_capture && fresh(*seen));
        if self.paired.take().is_some() {
            return Some(Feedback::Paired);
        }
        self.listening.take().map(|_| Feedback::Listening)
    }
}
