//! Explicit synthetic diagnostics: never access live capture, playback or storage.
use crate::{
    application::ports::{
        deployment::ModelRepository,
        diagnostics::{
            RecognitionEngine, RecognitionFactory, RecognitionPaths, SpeechEngine, SpeechFactory,
            VoicePaths,
        },
    },
    Result,
};
use serde::Serialize;
use std::{
    io::{self, Write},
    time::Instant,
};
const TEXTS: [&str; 2] = [
    "Hello. Your parent has approved this answer.",
    "Rain forms when tiny water droplets in clouds join together and become heavy enough to fall.",
];
#[derive(Serialize, Debug)]
pub struct VoiceMeasurement {
    pub characters: usize,
    pub first_chunk_seconds: Option<f64>,
    pub synthesis_seconds: f64,
    pub audio_seconds: f64,
    pub real_time_factor: f64,
}
struct CountingSink {
    started: Instant,
    first: Option<f64>,
    bytes: usize,
}
impl Write for CountingSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(bytes.len())
            .filter(|v| *v <= 22050 * 2 * 30)
            .ok_or_else(|| io::Error::other("Synthetic audio exceeds limit"))?;
        if !bytes.is_empty() && self.first.is_none() {
            self.first = Some(self.started.elapsed().as_secs_f64());
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub fn benchmark_voice(engine: &mut impl SpeechEngine) -> Result<Vec<VoiceMeasurement>> {
    let mut measurements = vec![];
    for text in TEXTS {
        let started = Instant::now();
        let mut sink = CountingSink {
            started,
            first: None,
            bytes: 0,
        };
        engine.synthesize(text, &mut sink)?;
        if sink.bytes == 0 || !sink.bytes.is_multiple_of(2) {
            return Err("Synthetic speech produced invalid PCM".into());
        }
        let elapsed = started.elapsed().as_secs_f64();
        let duration = sink.bytes as f64 / (22050.0 * 2.0);
        measurements.push(VoiceMeasurement {
            characters: text.chars().count(),
            first_chunk_seconds: sink.first,
            synthesis_seconds: elapsed,
            audio_seconds: duration,
            real_time_factor: elapsed / duration,
        });
    }
    Ok(measurements)
}
pub fn resample(pcm: &[u8]) -> Result<Vec<u8>> {
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > 22050 * 2 * 30 {
        return Err("Invalid synthetic PCM".into());
    }
    let source: Vec<_> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f64)
        .collect();
    let length = source.len() * 16000 / 22050;
    let mut output = Vec::with_capacity(length * 2);
    for index in 0..length {
        let position = index as f64 * 22050.0 / 16000.0;
        let left = position.floor() as usize;
        let right = (left + 1).min(source.len() - 1);
        let value = source[left] + (source[right] - source[left]) * (position - left as f64);
        output.extend_from_slice(&(value.round() as i16).to_le_bytes());
    }
    Ok(output)
}

pub fn voice_report<R: ModelRepository, F: SpeechFactory>(
    repository: &R,
    factory: &F,
    paths: VoicePaths<'_>,
) -> Result<serde_json::Value> {
    let model = super::deployment::models::validate_voice(repository, paths.directory)?;
    let mut engine = factory.open_speech(&model, paths.data)?;
    Ok(serde_json::json!({"mode":"cold_native_synthesis","samples":benchmark_voice(&mut engine)?}))
}
pub fn recognition_report<R: ModelRepository, S: SpeechFactory, F: RecognitionFactory>(
    repository: &R,
    speech: &S,
    recognition: &F,
    paths: RecognitionPaths<'_>,
) -> Result<serde_json::Value> {
    let checked = super::deployment::models::validate_voice(
        repository,
        paths.voice.parent().ok_or("Voice directory required")?,
    )?;
    if checked != paths.voice {
        return Err("Pinned voice model required".into());
    }
    let started = Instant::now();
    let mut recognizer = recognition.open_recognition(paths.model, paths.speaker)?;
    let load = started.elapsed().as_secs_f64();
    let mut engine = speech.open_speech(paths.voice, paths.data)?;
    let mut result = benchmark_recognition(&mut engine, &mut recognizer)?;
    result["load_seconds"] = serde_json::json!(load);
    Ok(result)
}
pub fn benchmark_recognition(
    speech: &mut impl SpeechEngine,
    recognizer: &mut impl RecognitionEngine,
) -> Result<serde_json::Value> {
    let mut generated = vec![];
    speech.synthesize("Hey buddy why do leaves change color", &mut generated)?;
    let audio = resample(&generated)?;
    let started = Instant::now();
    let mut result = None;
    for chunk in audio
        .chunks(3200)
        .chain(std::iter::repeat_n(&[0u8; 3200][..], 10))
    {
        if let Some(value) = recognizer.accept(chunk)? {
            result = Some(value);
        }
    }
    let decoded = result
        .map(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes))
        .transpose()?;
    Ok(
        serde_json::json!({"audio_seconds":audio.len() as f64/32000.0,"recognition_seconds":started.elapsed().as_secs_f64(),"completed_utterance":decoded.is_some(),"speaker_embedding":decoded.as_ref().is_some_and(|v|v["spk"].as_array().is_some_and(|s|s.len()==128))}),
    )
}
