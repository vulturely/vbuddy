//! Spoken timers, kept by the agent in memory only: a few at once, gone after a restart.
//! Time is passed in, so the rules are tested with any clock. No platform I/O here.
use fambuddy::domain::actions::Cancel;
use std::time::{Duration, Instant};

/// The most timers kept at once, running or waiting to ring.
pub const MAX_TIMERS: usize = 3;
/// The longest timer.
pub const MAX_LENGTH: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a finished timer may wait to ring while the FamBuddy cannot speak (busy,
/// muted, or without the hub); after that it is dropped unheard.
pub const RING_WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timer {
    length: Duration,
    ends: Instant,
}

/// Why a timer was not started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Full,
    TooLong,
}

/// A running timer: how long it was set for and how long is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Running {
    pub length: Duration,
    pub left: Duration,
}

#[derive(Debug, Default)]
pub struct Timers(Vec<Timer>);

impl Timers {
    /// Drops finished timers that waited too long to ring.
    fn expire(&mut self, now: Instant) {
        self.0
            .retain(|timer| now.saturating_duration_since(timer.ends) < RING_WINDOW);
    }

    pub fn start(&mut self, length: Duration, now: Instant) -> Result<(), Refusal> {
        self.expire(now);
        if length > MAX_LENGTH {
            return Err(Refusal::TooLong);
        }
        if self.0.len() >= MAX_TIMERS {
            return Err(Refusal::Full);
        }
        self.0.push(Timer {
            length,
            ends: now + length,
        });
        self.0.sort_by_key(|timer| timer.ends);
        Ok(())
    }

    /// The timers still running, the next to finish first.
    pub fn running(&self, now: Instant) -> Vec<Running> {
        self.0
            .iter()
            .filter(|timer| timer.ends > now)
            .map(|timer| Running {
                length: timer.length,
                left: timer.ends - now,
            })
            .collect()
    }

    /// Cancels running timers; returns the lengths of those cancelled.
    pub fn cancel(&mut self, which: Cancel, now: Instant) -> Vec<Duration> {
        let chosen = match which {
            Cancel::All => None,
            Cancel::Next => self.0.iter().position(|timer| timer.ends > now),
            Cancel::Length(length) => self
                .0
                .iter()
                .position(|timer| timer.ends > now && timer.length == length),
        };
        match (which, chosen) {
            (Cancel::All, _) => self
                .0
                .drain(..)
                .filter(|timer| timer.ends > now)
                .map(|timer| timer.length)
                .collect(),
            (_, Some(index)) => vec![self.0.remove(index).length],
            (_, None) => Vec::new(),
        }
    }

    /// True when a finished timer waits to ring.
    pub fn due(&mut self, now: Instant) -> bool {
        self.expire(now);
        self.0.first().is_some_and(|timer| timer.ends <= now)
    }

    /// Takes the next finished timer to ring, returning its length.
    pub fn ring(&mut self, now: Instant) -> Option<Duration> {
        self.due(now).then(|| self.0.remove(0).length)
    }
}
