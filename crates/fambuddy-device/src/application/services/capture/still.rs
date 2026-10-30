//! One photo of a page, read and deleted inside the capture process (docs/local-ai.md,
//! "Reading with the camera"). The agent offers a one-time request id in the capture
//! settings; the camera worker, the camera's only owner, opens the camera for that one
//! photo, closes it, reads the text in a sandboxed reader with no network, overwrites
//! the photo and returns only the text. The photo never leaves this process and is
//! never written to disk.
use super::camera::Frames;
use crate::{
    application::ports::camera::{CameraHost, FrameSource, Shot},
    Result,
};
use fambuddy::domain::actions::reading;
use serde_json::Value;
use std::time::{Duration, Instant};

/// How long the camera adjusts its exposure before the photo is kept.
pub const SETTLE: Duration = Duration::from_secs(1);
/// The longest the camera stays open for one photo.
pub const OPEN_LIMIT: Duration = Duration::from_secs(5);
/// The fewest seconds between two photos, whatever the agent asks.
pub const INTERVAL: Duration = Duration::from_secs(5);
/// How often the request is checked again while the camera is open.
const RECHECK: Duration = Duration::from_millis(200);

/// Overwrites every byte `bytes` holds or held (its whole capacity) with zeros.
pub fn wipe(bytes: &mut Vec<u8>) {
    bytes.clear();
    bytes.resize(bytes.capacity(), 0);
    std::hint::black_box(bytes.as_slice());
}

/// A photo being read. Wiped when dropped.
pub struct Photo(Vec<u8>);
impl Photo {
    pub fn new(jpeg: Vec<u8>) -> Self {
        Self(jpeg)
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}
impl Drop for Photo {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// The reading request the agent offers now, if a photo may be taken: authenticated,
/// unmuted, not speaking, the camera on, no live talk or view, and a request id.
pub fn request(state: &Value) -> Option<&str> {
    let id = state["still"].as_str()?;
    (state["authenticated"] == true
        && state["muted"] == false
        && state["paused"] != true
        && state["camera_enabled"] == true
        && state["talk"].is_null()
        && uuid::Uuid::parse_str(id).is_ok_and(|id| !id.is_nil()))
    .then_some(id)
}

/// Which requests the camera worker already answered, and when it last took a photo.
#[derive(Default)]
pub struct Stills {
    answered: Option<String>,
    taken: Option<Instant>,
}
impl Stills {
    /// Answers a new reading request in `state`, once: one photo read and deleted, or no
    /// text when photos come too often or none could be taken. True when it answered one.
    pub fn answer(&mut self, host: &mut impl CameraHost, device: &str, state: &Value) -> bool {
        let Some(id) = request(state).filter(|id| self.answered.as_deref() != Some(*id)) else {
            return false;
        };
        let id = id.to_owned();
        self.answered = Some(id.clone());
        let now = host.now();
        let allowed = self
            .taken
            .is_none_or(|taken| now.saturating_duration_since(taken) >= INTERVAL);
        let text = if allowed {
            self.taken = Some(now);
            read(host, device, &id)
        } else {
            String::new()
        };
        // The agent ignores an answer it no longer waits for; nothing else to do here.
        let _ = host.deliver(&id, &text);
        true
    }
}

/// The cleaned text on one photo for request `id`; empty when none could be taken or
/// read. The photo is wiped before this returns.
fn read(host: &mut impl CameraHost, device: &str, id: &str) -> String {
    let Ok(photo) = take(host, device, id) else {
        return String::new();
    };
    let text = host.read_text(photo.bytes()).unwrap_or_default();
    drop(photo);
    reading::clean(&text)
}

/// One photo: the camera is opened for it alone and closed before this returns. The
/// last whole frame after the exposure settled is kept; every other byte read is wiped.
fn take(host: &mut impl CameraHost, device: &str, id: &str) -> Result<Photo> {
    let mut source = host.open(device, Shot::Still)?;
    let mut frames = Frames::default();
    let opened = host.now();
    let mut checked = opened;
    let mut photo = None;
    while host.running() && host.now().saturating_duration_since(opened) < OPEN_LIMIT {
        if host.now().saturating_duration_since(checked) >= RECHECK {
            if request(&host.settings()?) != Some(id) {
                return Err("Reading withdrawn".into());
            }
            source.authorize();
            checked = host.now();
        }
        let Some(mut chunk) = source.read()? else {
            continue;
        };
        let received = host.now();
        let accepted = frames.accept(&chunk, received);
        wipe(&mut chunk);
        for frame in accepted? {
            photo = Some(Photo::new(frame));
        }
        if photo.is_some() && received.saturating_duration_since(opened) >= SETTLE {
            break;
        }
    }
    drop(source);
    photo.ok_or_else(|| "No photo".into())
}
