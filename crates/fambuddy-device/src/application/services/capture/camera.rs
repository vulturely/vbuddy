//! Explicit camera authority and bounded MJPEG framing, independent of V4L2.
use crate::{
    application::ports::camera::{CameraHost, FrameSource, Shot},
    Result,
};
use serde_json::Value;
use std::time::{Duration, Instant};
pub fn validate_jpeg(bytes: &[u8]) -> Result<()> {
    if bytes.len() < 4
        || bytes.len() > 262144
        || !bytes.starts_with(&[0xff, 0xd8])
        || !bytes.ends_with(&[0xff, 0xd9])
    {
        return Err("Invalid JPEG".into());
    }
    let mut offset = 2;
    while offset + 4 <= bytes.len() {
        if bytes[offset] != 0xff {
            return Err("Malformed JPEG".into());
        }
        let marker = bytes[offset + 1];
        offset += 2;
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        let size = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) as usize;
        if size < 2 || offset + size > bytes.len() {
            return Err("Malformed JPEG segment".into());
        }
        if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) {
            if size < 8 || bytes[offset + 2] != 8 {
                return Err("Unsupported JPEG".into());
            }
            let height = u16::from_be_bytes([bytes[offset + 3], bytes[offset + 4]]);
            let width = u16::from_be_bytes([bytes[offset + 5], bytes[offset + 6]]);
            if height == 0 || width == 0 || height > 720 || width > 1280 {
                return Err("JPEG dimensions exceed limit".into());
            }
            return Ok(());
        }
        offset += size;
    }
    Err("JPEG has no image dimensions".into())
}
fn session(state: &Value) -> Option<&str> {
    let session = state["camera_session"].as_str()?;
    (state["authenticated"] == true
        && state["muted"] == false
        && state["paused"] != true
        && state["camera_enabled"] == true
        && !session.is_empty()
        && session.len() <= 128
        && state["talk"].as_str() == Some(session))
    .then_some(session)
}
#[derive(Default)]
pub struct Frames {
    buffer: Vec<u8>,
    started: Option<Instant>,
}
/// Partial frames do not linger in memory once framing ends.
impl Drop for Frames {
    fn drop(&mut self) {
        super::still::wipe(&mut self.buffer);
    }
}
impl Frames {
    pub fn accept(&mut self, chunk: &[u8], now: Instant) -> Result<Vec<Vec<u8>>> {
        if self.started.is_some_and(|started| {
            now.saturating_duration_since(started) > Duration::from_millis(250)
        }) {
            self.buffer.clear();
            self.started = None;
        }
        if chunk.len() > 16384 || self.buffer.len() + chunk.len() > 524288 {
            return Err("Camera buffer exceeded limit".into());
        }
        if self.buffer.is_empty() {
            self.started = Some(now);
        }
        self.buffer.extend_from_slice(chunk);
        let mut frames = std::collections::VecDeque::new();
        while let Some(start) = self.buffer.windows(2).position(|b| b == [0xff, 0xd8]) {
            if start > 0 {
                self.buffer.drain(..start);
            }
            let Some(end) = self.buffer[2..]
                .windows(2)
                .position(|b| b == [0xff, 0xd9])
                .map(|i| i + 4)
            else {
                break;
            };
            let frame: Vec<_> = self.buffer.drain(..end).collect();
            validate_jpeg(&frame)?;
            if frames.len() == 2 {
                frames.pop_front();
            }
            frames.push_back(frame);
        }
        if self.buffer.is_empty() {
            self.started = None;
        }
        Ok(frames.into_iter().collect())
    }
}
pub fn validate_device(device: &str) -> Result<()> {
    if !device
        .strip_prefix("/dev/video")
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("Camera requires explicit V4L2 device".into());
    }
    Ok(())
}
pub fn run(host: &mut impl CameraHost, device: Option<&str>) -> Result<()> {
    let Some(device) = device else {
        return Ok(());
    };
    validate_device(device)?;
    let mut failed = None;
    let mut stills = super::still::Stills::default();
    while host.running() {
        let state = match host.settings() {
            Ok(value) => value,
            Err(_) => {
                host.wait(Duration::from_millis(200));
                continue;
            }
        };
        // A page to read: one photo, then back to waiting.
        if stills.answer(host, device, &state) {
            continue;
        }
        let Some(current) = session(&state)
            .filter(|s| failed.as_deref() != Some(*s))
            .map(str::to_owned)
        else {
            host.wait(Duration::from_millis(200));
            continue;
        };
        let mut source = host.open(device, Shot::Live)?;
        let mut frames = Frames::default();
        let mut last = host.now();
        let mut checked = host.now();
        let work = (|| -> Result<()> {
            while host.running() {
                if host.now().saturating_duration_since(checked) >= Duration::from_millis(200) {
                    if session(&host.settings()?) != Some(current.as_str()) {
                        break;
                    }
                    source.authorize();
                    checked = host.now();
                }
                if host.now().saturating_duration_since(last) >= Duration::from_secs(2) {
                    return Err("Camera frame timeout".into());
                }
                let Some(chunk) = source.read()? else {
                    continue;
                };
                let received = host.now();
                for frame in frames.accept(&chunk, received)? {
                    if session(&host.settings()?) != Some(current.as_str()) {
                        return Ok(());
                    }
                    source.authorize();
                    checked = host.now();
                    if host.now().saturating_duration_since(received) > Duration::from_millis(250) {
                        continue;
                    }
                    host.publish(&current, frame)?;
                    last = host.now();
                }
            }
            Ok(())
        })();
        drop(source);
        failed = Some(current);
        let _ = work;
    }
    Ok(())
}
