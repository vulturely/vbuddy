//! Reading a page held up to the camera, as the agent runs it (docs/local-ai.md,
//! "Reading with the camera"). A child says "read this" or "help me with this"; the
//! agent checks the camera and license, says a short cue, then asks the capture process
//! for one photo by a one-time request id it offers in the capture settings. The capture
//! process, the camera's only owner, takes that one photo, reads it offline and deletes
//! it; only the text comes back, once, for that id. One reading at a time, at most one
//! every `MIN_INTERVAL`, and a request nobody answers in time ends with a fixed sentence.
use fambuddy::domain::actions::{reading as page, ReadingTask};
use std::time::{Duration, Instant};

/// Said before the photo, so the child knows one is taken.
pub const CUE: &str = "Hold it still.";
/// Said, without approval, when nothing readable was found.
pub const UNREADABLE: &str = "I couldn't read that. Try holding it closer and steady.";
/// Said when a parent has not turned the camera on.
pub const CAMERA_OFF: &str = "A parent needs to turn on my camera for that.";
/// Said when the license does not include On-device AI.
pub const UNLICENSED: &str = "Reading needs a FamBuddy license with On-device AI.";
/// Said on a FamBuddy without a camera (or without the offline text reader).
pub const NO_CAMERA: &str = "I don't have a camera to read with.";
/// Said when asked again while reading, or too soon after the last reading.
pub const BUSY: &str = "I am still reading. Please wait a moment.";

/// The shortest time between two readings.
pub const MIN_INTERVAL: Duration = Duration::from_secs(10);
/// How long the capture process has to pick up the request once the cue was said.
pub const PICKUP: Duration = Duration::from_secs(10);
/// How long one reading may take from the request to the text, cue and photo included.
pub const DEADLINE: Duration = Duration::from_secs(45);

/// What reading needs now.
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    /// The installer found a camera and installed the text reader (`Configuration::reading`).
    pub camera: bool,
    /// The license includes On-device AI.
    pub licensed: bool,
    /// A parent turned the camera on (and the license includes Live camera).
    pub enabled: bool,
}
impl Gate {
    /// The fixed sentence that refuses reading now, if any.
    pub fn refusal(self) -> Option<&'static str> {
        if !self.camera {
            Some(NO_CAMERA)
        } else if !self.licensed {
            Some(UNLICENSED)
        } else if !self.enabled {
            Some(CAMERA_OFF)
        } else {
            None
        }
    }
}

/// Who asked to read what, under which one-time id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub task: ReadingTask,
    pub speaker: String,
    /// The words asked ("read this"), sent to the hub with the text.
    pub request: String,
}

struct Current {
    request: Request,
    started: Instant,
    /// When the cue was said and the photo may be taken.
    armed: Option<Instant>,
    /// The capture process was offered the request.
    offered: bool,
}

/// What the text the capture process returned leads to.
#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Readable, cleaned text for this request.
    Read { request: Request, page: String },
    /// Nothing worth saying was read; the fixed sentence is said.
    Unreadable,
    /// Not the request that is waiting (unknown, already answered, not offered or too
    /// late): ignored.
    Stale,
}

#[derive(Default)]
pub struct Reading {
    current: Option<Current>,
    last: Option<Instant>,
}

impl Reading {
    /// Starts a reading for `speaker`, unless one is running or the last one started less
    /// than `MIN_INTERVAL` ago (`Err(BUSY)`). Returns the request's one-time id.
    pub fn start(
        &mut self,
        task: ReadingTask,
        speaker: &str,
        request: &str,
        now: Instant,
    ) -> Result<String, &'static str> {
        if self.current.is_some()
            || self
                .last
                .is_some_and(|last| now.saturating_duration_since(last) < MIN_INTERVAL)
        {
            return Err(BUSY);
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.current = Some(Current {
            request: Request {
                id: id.clone(),
                task,
                speaker: speaker.to_owned(),
                request: request.to_owned(),
            },
            started: now,
            armed: None,
            offered: false,
        });
        self.last = Some(now);
        Ok(id)
    }

    /// The cue was said: the photo for request `id` may be taken now.
    pub fn arm(&mut self, id: &str, now: Instant) {
        if let Some(current) = self.current.as_mut().filter(|c| c.request.id == id) {
            current.armed.get_or_insert(now);
        }
    }

    /// The request id to offer the capture process now, if a photo may be taken.
    pub fn offer(&mut self, now: Instant) -> Option<String> {
        let current = self.current.as_mut()?;
        if current.armed.is_none() || now.saturating_duration_since(current.started) >= DEADLINE {
            return None;
        }
        current.offered = true;
        Some(current.request.id.clone())
    }

    /// The capture process's text for request `id`. Accepted once, only for the request
    /// it was offered, before the deadline.
    pub fn deliver(&mut self, id: &str, text: &str, now: Instant) -> Delivery {
        let current = match self.current.take() {
            Some(current)
                if current.request.id == id
                    && current.offered
                    && now.saturating_duration_since(current.started) < DEADLINE =>
            {
                current
            }
            other => {
                self.current = other;
                return Delivery::Stale;
            }
        };
        let cleaned = page::clean(text);
        if page::readable(&cleaned) {
            Delivery::Read {
                request: current.request,
                page: cleaned,
            }
        } else {
            Delivery::Unreadable
        }
    }

    /// Ends a reading nobody answered: past the deadline, or not picked up in time once
    /// armed. True when one ended, so the fixed sentence is said.
    pub fn expire(&mut self, now: Instant) -> bool {
        let expired = self.current.as_ref().is_some_and(|current| {
            now.saturating_duration_since(current.started) >= DEADLINE
                || current.armed.is_some_and(|armed| {
                    !current.offered && now.saturating_duration_since(armed) >= PICKUP
                })
        });
        if expired {
            self.current = None;
        }
        expired
    }

    /// Stops a reading at once (lost authority, a mute): nothing is said and a late text
    /// is ignored.
    pub fn cancel(&mut self) {
        self.current = None;
    }

    /// A reading runs: the indicator shows it.
    pub fn active(&self) -> bool {
        self.current.is_some()
    }
}

#[cfg(test)]
#[path = "../../tests/reading.rs"]
mod tests;
