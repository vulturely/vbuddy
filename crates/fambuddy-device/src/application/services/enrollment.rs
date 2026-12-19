use crate::application::ports::runtime::{CaptureHost, MicrophoneInput, RecognizerInput};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
#[derive(Deserialize)]
struct Sample {
    spk: Vec<f64>,
    spk_frames: usize,
}
pub fn sample(bytes: &[u8]) -> Option<Vec<f64>> {
    if bytes.len() > 65536 {
        return None;
    }
    let value: Sample = serde_json::from_slice(bytes).ok()?;
    (value.spk_frames >= 100
        && value.spk.len() == 128
        && value.spk.iter().all(|v| v.is_finite())
        && value.spk.iter().any(|v| *v != 0.0))
    .then_some(value.spk)
}

/// How long recording three phrases may take.
const RECORDING: Duration = Duration::from_secs(60);
/// How often recording for a parent's request checks the request still stands.
const RECHECK: Duration = Duration::from_millis(250);

/// Why recording stopped without three speaker vectors.
#[derive(Debug)]
enum Stopped {
    /// Another process holds the audio lease.
    Busy,
    /// Not enough clear speech was heard in time.
    Short,
    /// The request was withdrawn (listening unmuted, a newer request, the hub lost).
    Withdrawn,
    /// The microphone or recognizer failed.
    Failed(crate::Error),
}
impl From<Stopped> for crate::Error {
    fn from(stopped: Stopped) -> Self {
        match stopped {
            Stopped::Busy => "Audio busy".into(),
            Stopped::Short => "Insufficient enrollment samples".into(),
            Stopped::Withdrawn => "Enrollment withdrawn".into(),
            Stopped::Failed(error) => error,
        }
    }
}

/// Records three speaker vectors from the microphone within `RECORDING`; `wanted` is
/// asked every `RECHECK` whether to go on. Only vectors leave this function, never audio.
fn record<H: CaptureHost, R: RecognizerInput>(
    host: &mut H,
    recognizer: &mut R,
    wanted: &mut dyn FnMut(&mut H) -> bool,
) -> Result<Vec<Vec<f64>>, Stopped> {
    let mut microphone = host
        .open_microphone()
        .map_err(Stopped::Failed)?
        .ok_or(Stopped::Busy)?;
    let deadline = host.now() + RECORDING;
    let mut checked = host.now();
    let mut samples = Vec::new();
    while samples.len() < 3 && host.now() < deadline && host.running() {
        if host.now().saturating_duration_since(checked) >= RECHECK {
            if !wanted(host) {
                return Err(Stopped::Withdrawn);
            }
            checked = host.now();
        }
        if let Some(pcm) = microphone.read().map_err(Stopped::Failed)? {
            if let Some(result) = recognizer.accept(&pcm).map_err(Stopped::Failed)? {
                if let Some(vector) = sample(&result) {
                    samples.push(vector);
                }
            }
        }
    }
    if samples.len() != 3 {
        return Err(Stopped::Short);
    }
    Ok(samples)
}

pub fn enroll<H: CaptureHost, R: RecognizerInput>(
    host: &mut H,
    recognizer: Box<dyn FnOnce() -> crate::Result<R> + '_>,
) -> crate::Result<Vec<Vec<f64>>> {
    let state = host.request(&json!({"action":"settings"}))?;
    if state["authenticated"] != true || state["muted"] != true || state["paused"] != false {
        return Err("Enrollment requires authenticated microphone mute".into());
    }
    let mut recognizer = recognizer()?;
    Ok(record(host, &mut recognizer, &mut |_| true)?)
}

/// The parent's enrollment request the agent offers in its settings, while listening is
/// muted and nothing is said, unless this process already acted on it (`handled`).
pub fn requested(settings: &Value, handled: Option<&str>) -> Option<String> {
    let id = settings["enroll"].as_str()?;
    (settings["authenticated"] == true
        && settings["muted"] == true
        && settings["paused"] == false
        && Some(id) != handled)
        .then(|| id.to_owned())
}

/// Answers the parent's request `id` from the running capture process: tells the agent
/// recording started, records with the recognizer already loaded, then hands the agent
/// the vectors or a fixed reason. Recording stops if the agent stops offering `id`.
pub fn answer<H: CaptureHost, R: RecognizerInput>(
    host: &mut H,
    recognizer: &mut R,
    id: &str,
) -> crate::Result<()> {
    if host.request(&json!({"action":"enrolling","request":id}))?["ok"] != true {
        return Ok(());
    }
    recognizer.reset();
    let recorded = record(host, recognizer, &mut |host| {
        host.request(&json!({"action":"settings"}))
            .is_ok_and(|settings| {
                settings["enroll"] == id
                    && settings["authenticated"] == true
                    && settings["muted"] == true
            })
    });
    recognizer.reset();
    let reason = match recorded {
        // Held to the hub's own rule first, so a weak voice is a normal failure rather
        // than a step the agent refuses.
        Ok(samples) if fambuddy::domain::enrollment::valid_samples(&samples) => {
            host.request(&json!({"action":"enrolled","request":id,"samples":samples}))?;
            return Ok(());
        }
        Ok(_) | Err(Stopped::Short) => "speech",
        Err(Stopped::Withdrawn) => return Ok(()),
        Err(Stopped::Busy | Stopped::Failed(_)) => "microphone",
    };
    host.request(&json!({"action":"enroll_failed","request":id,"reason":reason}))?;
    Ok(())
}
