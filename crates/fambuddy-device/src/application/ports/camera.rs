//! Portable camera controller boundaries; native adapters own devices and IPC.
use crate::Result;
use serde_json::Value;
use std::time::{Duration, Instant};
pub trait FrameSource {
    fn read(&mut self) -> Result<Option<Vec<u8>>>;
    fn authorize(&mut self);
}
/// What the camera is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    /// A parent's live view.
    Live,
    /// One photo of a page to read, at a higher resolution.
    Still,
}
pub trait CameraHost {
    type Source: FrameSource;
    fn settings(&mut self) -> Result<Value>;
    fn open(&mut self, device: &str, shot: Shot) -> Result<Self::Source>;
    fn publish(&mut self, session: &str, frame: Vec<u8>) -> Result<()>;
    /// The text on one photo, read offline in a bounded, sandboxed reader.
    fn read_text(&mut self, photo: &[u8]) -> Result<String>;
    /// Returns the text read for a reading request; empty when nothing was read.
    fn deliver(&mut self, request: &str, text: &str) -> Result<()>;
    fn now(&self) -> Instant;
    fn wait(&mut self, duration: Duration);
    fn running(&mut self) -> bool;
}
