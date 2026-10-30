use crate::application::ports::runtime::Speaker;
use serde::Deserialize;
use std::time::{Duration, Instant};
pub mod camera;
pub mod still;

#[derive(Deserialize)]
struct Word {
    word: String,
    conf: f64,
}
#[derive(Deserialize)]
struct Recognition {
    text: String,
    result: Vec<Word>,
    spk: Vec<f64>,
    spk_frames: usize,
}
#[derive(Debug, PartialEq)]
pub struct Recognized {
    pub speaker: String,
    pub text: String,
}
pub fn recognize(bytes: &[u8], speakers: &[Speaker], threshold: f64) -> Option<Recognized> {
    if bytes.len() > 65536 || !threshold.is_finite() || !(0.7..=1.0).contains(&threshold) {
        return None;
    }
    let result: Recognition = serde_json::from_slice(bytes).ok()?;
    if result.text.is_empty()
        || result.text.len() > 8192
        || result.spk_frames < 100
        || result.result.is_empty()
        || result
            .result
            .iter()
            .any(|w| w.word.is_empty() || !w.conf.is_finite() || !(0.7..=1.0).contains(&w.conf))
        || result
            .result
            .iter()
            .map(|w| w.word.as_str())
            .collect::<Vec<_>>()
            != result.text.split_whitespace().collect::<Vec<_>>()
    {
        return None;
    }
    let mut scores: Vec<_> = speakers
        .iter()
        .filter_map(|s| {
            let id = uuid::Uuid::parse_str(&s.id).ok()?;
            if id.is_nil() {
                return None;
            }
            let score = s
                .samples
                .iter()
                .filter_map(|v| similarity(&result.spk, v))
                .fold(-1.0, f64::max);
            Some((score, s.id.clone()))
        })
        .collect();
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    let best = scores.first()?;
    if best.0 < threshold || best.0 - scores.get(1).map_or(-1.0, |s| s.0) < 0.1 {
        return None;
    }
    Some(Recognized {
        speaker: best.1.clone(),
        text: result.text,
    })
}
fn similarity(a: &[f64], b: &[f64]) -> Option<f64> {
    if a.len() != 128 || b.len() != 128 || a.iter().chain(b).any(|v| !v.is_finite()) {
        return None;
    }
    let sa = a.iter().map(|v| v.abs()).fold(0.0, f64::max);
    let sb = b.iter().map(|v| v.abs()).fold(0.0, f64::max);
    if sa == 0.0 || sb == 0.0 {
        return None;
    }
    let (mut dot, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        let a = a / sa;
        let b = b / sb;
        dot += a * b;
        aa += a * a;
        bb += b * b;
    }
    Some(dot / (aa * bb).sqrt())
}
#[derive(Default)]
pub struct WakeSession {
    followup: Option<(String, String, Instant)>,
}
pub struct Wake {
    pub speaker: String,
    pub wake_word: String,
    pub question: String,
    pub cue: bool,
}
impl WakeSession {
    pub fn reset(&mut self) {
        self.followup = None;
    }
    pub fn rearm(&mut self, speaker: String, wake_word: String, now: Instant) {
        self.followup = Some((speaker, wake_word, now + Duration::from_secs(8)));
    }
    pub fn accept(&mut self, result: Recognized, wake: &str, now: Instant) -> Option<Wake> {
        let text = result.text.to_lowercase();
        let words: Vec<_> = text.split_whitespace().collect();
        let wake = wake.to_lowercase();
        let prefix: Vec<_> = wake.split_whitespace().collect();
        let cue = !prefix.is_empty() && words.starts_with(&prefix);
        let question = if cue {
            words[prefix.len()..].join(" ")
        } else if self
            .followup
            .as_ref()
            .is_some_and(|(s, phrase, t)| s == &result.speaker && phrase == &wake && now < *t)
        {
            words.join(" ")
        } else {
            self.reset();
            return None;
        };
        self.reset();
        if question.len() > 8000 {
            return None;
        }
        Some(Wake {
            speaker: result.speaker,
            wake_word: wake,
            question,
            cue,
        })
    }
}

#[cfg(all(feature = "linux", target_os = "linux"))]
pub mod linux;

pub mod runtime;
