use crate::application::ports::runtime::Speaker;
use serde::Deserialize;
use std::time::{Duration, Instant};
pub mod camera;
pub mod still;

#[derive(Deserialize)]
struct Word {
    word: String,
    conf: serde_json::Value,
}
#[derive(Deserialize)]
struct Recognition {
    #[serde(default)]
    text: String,
    #[serde(default)]
    result: Vec<Word>,
    #[serde(default)]
    spk: Vec<f64>,
    #[serde(default)]
    spk_frames: usize,
}
#[derive(Debug, PartialEq)]
pub struct Recognized {
    /// The enrolled voice that clearly matched, or empty for a voice the device could not
    /// tell apart: the hub treats that speaker as a child.
    pub speaker: String,
    pub text: String,
}
/// The speaker of speech whose voice matched no enrolled voice clearly.
pub const UNRECOGNIZED: &str = "";
/// Least speech, in 10 ms frames, that yields a usable voice match (about one second).
const SPEECH_FRAMES: usize = 100;
/// How far the best voice must lead the next one, so one voice is not taken for another.
const VOICE_MARGIN: f64 = 0.1;
/// The words together must be recognized at least this surely on average...
const MEAN_CONFIDENCE: f64 = 0.7;
/// ...and none of them less surely than this.
const WORD_CONFIDENCE: f64 = 0.5;
/// One heard word and how sure recognition was of it.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct HeardWord {
    pub word: String,
    pub confidence: Option<f64>,
}
/// How closely the speech matched one enrolled voice.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct VoiceScore {
    pub voice: String,
    pub similarity: f64,
}
/// Why one recognition result was accepted or not, for `listen-test`. It holds what was
/// heard, so it is shown to the administrator only and never logged or stored.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Diagnosis {
    pub text: String,
    pub words: Vec<HeardWord>,
    pub speech_frames: usize,
    /// Best first.
    pub voices: Vec<VoiceScore>,
    /// `None` when accepted.
    pub rejected: Option<&'static str>,
    /// For accepted speech whose voice matched no enrolled voice clearly: why. The
    /// speech is still taken, as a child's.
    pub unrecognized: Option<&'static str>,
    #[serde(skip)]
    pub recognized: Option<Recognized>,
}
pub fn recognize(bytes: &[u8], speakers: &[Speaker], threshold: f64) -> Option<Recognized> {
    diagnose(bytes, speakers, threshold).recognized
}
/// Every check the listener applies to one result, in order, with the first that fails.
pub fn diagnose(bytes: &[u8], speakers: &[Speaker], threshold: f64) -> Diagnosis {
    let mut diagnosis = Diagnosis {
        text: String::new(),
        words: vec![],
        speech_frames: 0,
        voices: vec![],
        rejected: None,
        unrecognized: None,
        recognized: None,
    };
    if bytes.len() > 65536 || !threshold.is_finite() || !(0.7..=1.0).contains(&threshold) {
        diagnosis.rejected = Some("the result or the voice threshold is invalid");
        return diagnosis;
    }
    let Ok(result) = serde_json::from_slice::<Recognition>(bytes) else {
        diagnosis.rejected = Some("the result could not be read");
        return diagnosis;
    };
    diagnosis.text = result.text.clone();
    diagnosis.speech_frames = result.spk_frames;
    diagnosis.words = result
        .result
        .iter()
        .map(|w| HeardWord {
            word: w.word.clone(),
            confidence: w.conf.as_f64(),
        })
        .collect();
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
    diagnosis.voices = scores
        .iter()
        .map(|(similarity, voice)| VoiceScore {
            voice: voice.clone(),
            similarity: *similarity,
        })
        .collect();
    let confidences: Vec<f64> = result
        .result
        .iter()
        .filter_map(|w| w.conf.as_f64().filter(|conf| conf.is_finite()))
        .collect();
    let readable = confidences.len() == result.result.len()
        && confidences.iter().all(|conf| (0.0..=1.0).contains(conf));
    let mean = confidences.iter().sum::<f64>() / confidences.len().max(1) as f64;
    diagnosis.rejected = if result.text.is_empty() || result.result.is_empty() {
        Some("nothing was recognized")
    } else if result.text.len() > 8192 {
        Some("the speech was too long")
    } else if result.spk_frames < SPEECH_FRAMES || result.spk.len() != 128 {
        Some("too little speech (speak about a second or more, without pausing)")
    } else if result.result.iter().any(|w| w.word.is_empty()) || !readable {
        Some("the result could not be read")
    } else if mean < MEAN_CONFIDENCE {
        Some("the words were recognized with less than 70% confidence on average")
    } else if confidences.iter().any(|conf| *conf < WORD_CONFIDENCE) {
        Some("a word was recognized with less than 50% confidence")
    } else if result
        .result
        .iter()
        .map(|w| w.word.as_str())
        .collect::<Vec<_>>()
        != result.text.split_whitespace().collect::<Vec<_>>()
    {
        Some("the words and the text disagree")
    } else {
        None
    };
    if diagnosis.rejected.is_some() {
        return diagnosis;
    }
    diagnosis.unrecognized = if scores.is_empty() {
        Some("no voice is enrolled")
    } else if scores[0].0 < threshold {
        Some("the voice does not match an enrolled voice closely enough")
    } else if scores[0].0 - scores.get(1).map_or(-1.0, |s| s.0) < VOICE_MARGIN {
        Some("the voice matches two enrolled voices about equally")
    } else {
        None
    };
    diagnosis.recognized = Some(Recognized {
        speaker: if diagnosis.unrecognized.is_some() {
            UNRECOGNIZED.to_owned()
        } else {
            scores[0].1.clone()
        },
        text: result.text,
    });
    diagnosis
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
