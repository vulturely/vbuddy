//! `listen-test`: what the listener makes of real speech, for an administrator at the
//! device. It uses the configured microphone, recognizer, voices and wake phrase, and the
//! same checks as the listener (`capture::diagnose`). What it hears is printed to the
//! administrator's terminal only: never logged, stored or sent.
use crate::application::{
    ports::runtime::{CaptureHost, MicrophoneInput, RecognizerInput, Speaker},
    services::capture::diagnose,
};
use serde_json::{json, Value};
use std::time::Duration;

/// Longest a test may listen.
pub const MAX_SECONDS: u64 = 60;

pub fn listen<H: CaptureHost, R: RecognizerInput>(
    host: &mut H,
    recognizer: Box<dyn FnOnce() -> crate::Result<R> + '_>,
    threshold: f64,
    seconds: u64,
) -> crate::Result<Value> {
    if !(1..=MAX_SECONDS).contains(&seconds) {
        return Err(format!("Listen for 1 to {MAX_SECONDS} seconds").into());
    }
    let settings = host.request(&json!({"action":"settings"}))?;
    if settings["authenticated"] != true {
        return Err("The FamBuddy agent is not connected to its hub".into());
    }
    // Never record while listening is off: the room was told the microphone is muted, and
    // the capture light is off.
    if settings["muted"] != false {
        return Err(
            "Listening is muted; turn it on from the FamBuddy app before a listen test".into(),
        );
    }
    let wake = settings["wake_word"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let voices = host.request(&json!({"action":"voices"}))?;
    let speakers: Vec<Speaker> = serde_json::from_value(voices["voices"].clone())?;
    let mut recognizer = recognizer()?;
    let mut microphone = host
        .open_microphone()?
        .ok_or("The microphone is busy: stop fambuddy-capture first")?;
    let deadline = host.now() + Duration::from_secs(seconds);
    let prefix: Vec<_> = wake.split_whitespace().collect();
    let mut heard = vec![];
    while host.now() < deadline && host.running() {
        let Some(pcm) = microphone.read()? else {
            continue;
        };
        let Some(result) = recognizer.accept(&pcm)? else {
            continue;
        };
        let diagnosis = diagnose(&result, &speakers, threshold);
        if diagnosis.text.is_empty() && diagnosis.words.is_empty() {
            continue;
        }
        let lower = diagnosis.text.to_lowercase();
        let words: Vec<_> = lower.split_whitespace().collect();
        let mut line = serde_json::to_value(&diagnosis)?;
        line["wake_phrase_first"] = (!prefix.is_empty() && words.starts_with(&prefix)).into();
        heard.push(line);
    }
    Ok(json!({
        "wake_phrase": wake,
        "enrolled_voices": speakers.len(),
        "voice_threshold": threshold,
        "heard": heard,
    }))
}
