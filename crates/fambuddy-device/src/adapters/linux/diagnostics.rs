//! Native composition only; portable services own validation and report policy.
use super::{recognition::VoskRecognizer, speech::synthesize_library};
use crate::{
    application::{ports::diagnostics::*, services::diagnostics},
    repositories::models::FileModelRepository,
    Result,
};
use std::{
    io::Write,
    path::{Path, PathBuf},
};
pub struct NativeEngines {
    pub piper: PathBuf,
    pub vosk: PathBuf,
}
impl Default for NativeEngines {
    fn default() -> Self {
        Self {
            piper: "libpiper.so".into(),
            vosk: "libvosk.so".into(),
        }
    }
}
pub struct Voice {
    library: PathBuf,
    model: PathBuf,
    data: PathBuf,
}
impl SpeechEngine for Voice {
    fn synthesize(&mut self, text: &str, mut output: &mut dyn Write) -> Result<()> {
        synthesize_library(&self.library, &self.model, text, &self.data, &mut output)
    }
}
impl SpeechFactory for NativeEngines {
    type Engine = Voice;
    fn open_speech(&self, model: &Path, data: &Path) -> Result<Voice> {
        Ok(Voice {
            library: self.piper.clone(),
            model: model.to_owned(),
            data: data.to_owned(),
        })
    }
}
impl RecognitionEngine for VoskRecognizer {
    fn accept(&mut self, pcm: &[u8]) -> Result<Option<Vec<u8>>> {
        self.accept(pcm)
    }
}
impl RecognitionFactory for NativeEngines {
    type Engine = VoskRecognizer;
    fn open_recognition(&self, model: &Path, speaker: &Path) -> Result<VoskRecognizer> {
        VoskRecognizer::open_library(&self.vosk, model, speaker)
    }
}
pub fn benchmark_voice(directory: &Path, data: &Path) -> Result<serde_json::Value> {
    diagnostics::voice_report(
        &FileModelRepository,
        &NativeEngines::default(),
        VoicePaths { directory, data },
    )
}
pub fn benchmark_recognition(
    model: &Path,
    speaker: &Path,
    voice: &Path,
    data: &Path,
) -> Result<serde_json::Value> {
    diagnostics::recognition_report(
        &FileModelRepository,
        &NativeEngines::default(),
        &NativeEngines::default(),
        RecognitionPaths {
            model,
            speaker,
            voice,
            data,
        },
    )
}
