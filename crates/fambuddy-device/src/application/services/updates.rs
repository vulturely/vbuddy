//! The agent's side of signed updates: report what the root updater saw, and ask it to
//! install when a parent allows it and the Buddy is idle. The agent cannot install
//! anything itself and cannot choose what gets installed.
use crate::domain::update::{request_for, UpdateRequest, UpdateSettings, UpdateStatus};
use std::time::{Duration, Instant};

/// How long the Buddy must stay quiet before it counts as idle, so an update does not
/// start between a wake word and the question that follows it.
pub const QUIET: Duration = Duration::from_secs(60);

/// What the agent should do after one look at the updater's status.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct UpdateStep {
    /// Send this to the hub; it differs from what the hub last heard.
    pub report: Option<UpdateStatus>,
    /// Write this request; it differs from the last one written.
    pub request: Option<UpdateRequest>,
}

#[derive(Default)]
pub struct UpdateAgent {
    written: Option<UpdateRequest>,
    busy_at: Option<Instant>,
}
impl UpdateAgent {
    /// Idle once nothing has been busy for the quiet period.
    pub fn idle(&mut self, busy: bool, now: Instant) -> bool {
        if busy {
            self.busy_at = Some(now);
        }
        self.busy_at
            .is_none_or(|at| now.saturating_duration_since(at) >= QUIET)
    }
    /// Compares the updater's status with the hub's settings. The first look always writes
    /// the request, replacing any left by an earlier agent run; after that only changes
    /// are written.
    pub fn step(
        &mut self,
        settings: &UpdateSettings,
        status: Option<&UpdateStatus>,
        idle: bool,
    ) -> UpdateStep {
        let Some(status) = status else {
            return UpdateStep::default();
        };
        let report = (settings.reported != *status).then(|| status.clone());
        let wanted = request_for(settings, status, idle);
        let request = match self.written {
            Some(written) if written == wanted => None,
            _ => Some(wanted),
        };
        UpdateStep { report, request }
    }
    /// After a wake word or a question: the last request written, no longer idle, if it
    /// said idle. Waiting for the next look would leave the updater free to start.
    pub fn interrupted(&self) -> Option<UpdateRequest> {
        self.written
            .filter(|written| written.idle)
            .map(|written| UpdateRequest {
                idle: false,
                ..written
            })
    }
    /// Records a request once it is safely written, so a failed write is retried.
    pub fn written(&mut self, request: UpdateRequest) {
        self.written = Some(request);
    }
}
