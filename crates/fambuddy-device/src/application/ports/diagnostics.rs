use crate::Result;
use std::io::Write;
use std::path::Path;
pub struct VoicePaths<'a> {
    pub directory: &'a Path,
    pub data: &'a Path,
}
pub struct RecognitionPaths<'a> {
    pub model: &'a Path,
    pub speaker: &'a Path,
    pub voice: &'a Path,
    pub data: &'a Path,
}
pub trait SpeechFactory {
    type Engine: SpeechEngine;
    fn open_speech(&self, model: &Path, data: &Path) -> Result<Self::Engine>;
}
pub trait RecognitionFactory {
    type Engine: RecognitionEngine;
    fn open_recognition(&self, model: &Path, speaker: &Path) -> Result<Self::Engine>;
}
pub trait SpeechEngine {
    fn synthesize(&mut self, text: &str, output: &mut dyn Write) -> Result<()>;
}
pub trait RecognitionEngine {
    fn accept(&mut self, pcm: &[u8]) -> Result<Option<Vec<u8>>>;
}
