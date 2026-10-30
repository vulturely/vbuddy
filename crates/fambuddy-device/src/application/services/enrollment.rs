use serde::Deserialize;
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

pub fn enroll<
    H: crate::application::ports::runtime::CaptureHost,
    R: crate::application::ports::runtime::RecognizerInput,
>(
    host: &mut H,
    recognizer: Box<dyn FnOnce() -> crate::Result<R> + '_>,
) -> crate::Result<Vec<Vec<f64>>> {
    use crate::application::ports::runtime::MicrophoneInput;
    let state = host.request(&serde_json::json!({"action":"settings"}))?;
    if state["authenticated"] != true || state["muted"] != true || state["paused"] != false {
        return Err("Enrollment requires authenticated microphone mute".into());
    }
    let mut recognizer = recognizer()?;
    let mut microphone = host.open_microphone()?.ok_or("Audio busy")?;
    let deadline = host.now() + std::time::Duration::from_secs(60);
    let mut samples = Vec::new();
    while samples.len() < 3 && host.now() < deadline && host.running() {
        if let Some(pcm) = microphone.read()? {
            if let Some(result) = recognizer.accept(&pcm)? {
                if let Some(vector) = sample(&result) {
                    samples.push(vector);
                }
            }
        }
    }
    if samples.len() != 3 {
        return Err("Insufficient enrollment samples".into());
    }
    Ok(samples)
}
