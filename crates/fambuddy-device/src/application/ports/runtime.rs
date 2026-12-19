use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Speaker {
    pub id: String,
    pub samples: Vec<Vec<f64>>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Settings {
    pub device: String,
    pub wake_word: String,
    pub muted: bool,
    pub camera_enabled: bool,
    pub captions_enabled: bool,
    /// A parent set the PIN the screen asks for before changing Wi-Fi.
    #[serde(default)]
    pub screen_pin_set: bool,
    /// Automatic updates, a parent's "update now", and what the hub last heard.
    #[serde(default)]
    pub updates: crate::domain::update::UpdateSettings,
    /// The license includes On-device AI, which reading with the camera is part of.
    #[serde(default)]
    pub on_device_ai: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Playback {
    pub turn: String,
    pub text: String,
    pub expires_at: String,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Output {
    pub settings: Vec<Settings>,
    pub voices: Vec<Speaker>,
    pub playback: Option<Playback>,
    pub playback_allowed: bool,
    pub authorized_playback: Option<String>,
    pub talk: Option<String>,
    pub camera_session: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Paired,
    Listening,
}
impl Notice {
    pub fn phrase(self) -> &'static str {
        match self {
            Self::Paired => "I am paired",
            Self::Listening => "I am listening now",
        }
    }
}
pub const FRESHNESS: Duration = Duration::from_secs(2);

pub trait RecognizerInput {
    fn accept(&mut self, pcm: &[u8]) -> crate::Result<Option<Vec<u8>>>;
    fn reset(&mut self);
}
pub trait MicrophoneInput {
    fn read(&mut self) -> crate::Result<Option<Vec<u8>>>;
}
pub trait CaptureHost {
    type Microphone: MicrophoneInput;
    fn request(&mut self, value: &serde_json::Value) -> crate::Result<serde_json::Value>;
    fn open_microphone(&mut self) -> crate::Result<Option<Self::Microphone>>;
    fn now(&self) -> std::time::Instant;
    fn wait(&mut self, duration: Duration);
    fn running(&mut self) -> bool;
}

#[cfg(all(feature = "linux", target_os = "linux"))]
pub mod gateway {
    use fambuddy::grpc::{device_command_request::Command, GatewayOutput, WatchDeviceResponse};
    pub type Reply<T> =
        std::pin::Pin<Box<dyn std::future::Future<Output = crate::Result<T>> + Send>>;
    pub trait GatewayPort: Send + Sync {
        fn command(&self, command: Command) -> Reply<GatewayOutput>;
        /// A one-use setup code for a parent at the screen. Separate from `command`
        /// because the reply carries the code itself, which `GatewayOutput` — a parent's
        /// response body and watch payload — must never do.
        fn mint_setup_code(
            &self,
            request: fambuddy::grpc::MintSetupCodeRequest,
        ) -> Reply<fambuddy::grpc::MintSetupCodeResponse>;
        fn watch(&self) -> Reply<tonic::codegen::BoxStream<WatchDeviceResponse>>;
        /// The family server's voice through the hub; an error means use the device voice.
        fn speak(
            &self,
            request: fambuddy::grpc::SpeakDeviceRequest,
        ) -> Reply<tonic::codegen::BoxStream<fambuddy::grpc::SpeakDeviceResponse>>;
    }
}

#[cfg(all(feature = "linux", target_os = "linux"))]
pub trait SpeechOutput: Send + Sync {
    fn speak(
        &self,
        config: &crate::domain::configuration::Configuration,
        spoken: super::voice::Spoken<'_>,
        deadline: std::time::Instant,
        authorized: &dyn Fn() -> bool,
        started: &dyn Fn(),
    ) -> crate::Result<bool>;
}
