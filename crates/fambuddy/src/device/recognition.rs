//! Validate local Vosk output before it enters the portable wake-word runtime.
use super::LocalRecognition;
use crate::protocol::Speaker;
use serde::Deserialize;

#[derive(Deserialize)]
struct SpeechResult {
    text: String,
    result: Vec<Word>,
    spk: Vec<f64>,
    spk_frames: usize,
}

#[derive(Deserialize)]
struct Word {
    word: String,
    conf: f32,
}

/// Local engine output only. Embeddings never become gateway command fields.
/// Thresholds match the default Linux adapter: 100 frames, 0.8 similarity,
/// 0.1 separation from the next speaker and 0.7 confidence for every word.
pub fn recognize_vosk(bytes: &[u8], enrolled: &[Speaker]) -> Option<LocalRecognition> {
    if bytes.len() > 65_536 {
        return None;
    }
    let result: SpeechResult = serde_json::from_slice(bytes).ok()?;
    if result.spk_frames < 100
        || result.text.is_empty()
        || result.text.len() > 8192
        || result.result.is_empty()
        || result.result.iter().any(|word| {
            word.word.is_empty() || !word.conf.is_finite() || !(0.7..=1.0).contains(&word.conf)
        })
    {
        return None;
    }
    let words: Vec<_> = result
        .result
        .iter()
        .map(|word| word.word.as_str())
        .collect();
    if words != result.text.split_whitespace().collect::<Vec<_>>() {
        return None;
    }
    let mut best = None;
    let mut first = -1.0_f64;
    let mut second = -1.0_f64;
    for voice in enrolled {
        if voice.id.is_nil() {
            return None;
        }
        let score = voice
            .samples
            .iter()
            .filter_map(|sample| similarity(&result.spk, sample))
            .fold(-1.0_f64, f64::max);
        if score > first {
            second = first;
            first = score;
            best = Some(voice.id);
        } else {
            second = second.max(score);
        }
    }
    if first < 0.8 || first - second < 0.1 {
        return None;
    }
    Some(LocalRecognition {
        text: result.text,
        speaker: best,
        confidence: result
            .result
            .iter()
            .map(|word| word.conf)
            .fold(1.0, f32::min),
        ambiguous_speaker: false,
    })
}

fn similarity(left: &[f64], right: &[f64]) -> Option<f64> {
    if left.len() != 128
        || right.len() != 128
        || left.iter().chain(right).any(|value| !value.is_finite())
    {
        return None;
    }
    // Scale before the dot product so finite but large vectors cannot overflow.
    let left_scale = left.iter().map(|v| v.abs()).fold(0.0, f64::max);
    let right_scale = right.iter().map(|v| v.abs()).fold(0.0, f64::max);
    if left_scale == 0.0 || right_scale == 0.0 {
        return None;
    }
    let (mut dot, mut a, mut b) = (0.0, 0.0, 0.0);
    for (left, right) in left.iter().zip(right) {
        let left = left / left_scale;
        let right = right / right_scale;
        dot += left * right;
        a += left * left;
        b += right * right;
    }
    Some(dot / (a * b).sqrt())
}
