//! FamBuddy speech on every host: the family server's voice when it answers in time,
//! otherwise the device's own voice, and never both for one phrase.
use crate::application::ports::voice::{Gate, LocalVoice, PcmOutput, ServerVoice, Spoken};
use std::time::{Duration, Instant};

/// How long the server has to start before the device's own voice speaks instead.
pub const FIRST_AUDIO: Duration = Duration::from_secs(2);

pub struct Voices<'a> {
    pub server: &'a dyn ServerVoice,
    pub output: &'a dyn PcmOutput,
    pub local: &'a dyn LocalVoice,
}

pub fn speak(voices: &Voices<'_>, spoken: Spoken<'_>, gate: &Gate<'_>) -> crate::Result<bool> {
    if !(gate.authorized)() {
        return Ok(false);
    }
    // A basic action's reply stays on the device.
    if let Spoken::Action(text) = spoken {
        return voices.local.speak(text, gate);
    }
    let until = (Instant::now() + FIRST_AUDIO).min(gate.deadline);
    match voices.server.open(spoken, until) {
        // Once the server's voice has started, a later failure ends the phrase rather than
        // repeating it in a second voice.
        Some((first, rest)) => voices.output.play(first, rest, gate),
        None => voices.local.speak(spoken.text(), gate),
    }
}

#[cfg(test)]
#[path = "../../tests/voice.rs"]
mod tests;
