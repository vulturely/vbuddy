//! Ports for FamBuddy speech on any host: the family server's voice, a PCM player and
//! the device's own voice.
use super::runtime::Notice;
use std::time::Instant;

/// A phrase to speak, with what the family server needs to check it may be spoken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spoken<'a> {
    /// The approved answer whose playback this device holds.
    Answer {
        turn: &'a str,
        text: &'a str,
    },
    Notice(Notice),
    /// A basic action's reply (the time, a timer, a calculation): only ever spoken in the
    /// device's own voice, never sent to the family server.
    Action(&'a str),
}
impl Spoken<'_> {
    pub fn text(&self) -> &str {
        match self {
            Self::Answer { text, .. } | Self::Action(text) => text,
            Self::Notice(notice) => notice.phrase(),
        }
    }
}

/// Signed 16-bit little-endian mono PCM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pcm {
    pub samples: Vec<u8>,
    pub sample_rate: u32,
}

/// When speech must stop, whether it is still allowed, and what to do once it is heard.
pub struct Gate<'a> {
    pub deadline: Instant,
    pub authorized: &'a dyn Fn() -> bool,
    pub started: &'a dyn Fn(),
}

/// The rest of the server's audio; each item waits for the next piece.
pub type PcmPieces<'a> = Box<dyn Iterator<Item = crate::Result<Pcm>> + 'a>;

pub trait ServerVoice {
    /// The first piece of the family server's audio and the rest, or `None` when the server
    /// has nothing by `until`.
    fn open<'a>(&'a self, spoken: Spoken<'_>, until: Instant) -> Option<(Pcm, PcmPieces<'a>)>;
}
pub trait PcmOutput {
    /// Plays audio until it ends, the deadline passes or it is no longer authorized.
    fn play(&self, first: Pcm, rest: PcmPieces<'_>, gate: &Gate<'_>) -> crate::Result<bool>;
}
pub trait LocalVoice {
    fn speak(&self, text: &str, gate: &Gate<'_>) -> crate::Result<bool>;
}
