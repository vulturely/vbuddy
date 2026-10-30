use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Configuration {
    pub socket: PathBuf,
    pub capture_uid: u32,
    pub gateway: String,
    pub credential_file: PathBuf,
    pub ca: PathBuf,
    pub model: PathBuf,
    pub vosk_library: PathBuf,
    pub speaker_model: PathBuf,
    pub voice_model: PathBuf,
    pub espeak_data: PathBuf,
    pub indicator_file: Option<PathBuf>,
    pub microphone: String,
    pub speaker: String,
    #[serde(default = "similarity")]
    pub speaker_similarity: f64,
    #[serde(default = "yes")]
    pub voice_feedback: bool,
    pub webrtc: bool,
    #[serde(default)]
    pub turn_urls: Vec<String>,
    #[serde(default)]
    pub display_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_uid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_socket: Option<PathBuf>,
    #[serde(default)]
    #[serde(alias = "camera_device")]
    pub camera: Option<String>,
    /// The agent may read a page held up to the camera: the installer found a camera and
    /// installed and checked the offline text reader (docs/local-ai.md).
    #[serde(default)]
    pub reading: bool,
    /// The root updater's status, reported to the hub. `None` turns update reporting off.
    pub update_status_file: Option<PathBuf>,
    /// Where the agent asks the root updater to install. `None` turns requests off.
    pub update_request_file: Option<PathBuf>,
}
fn similarity() -> f64 {
    0.8
}
fn yes() -> bool {
    true
}
impl Configuration {
    pub fn validate(&self) -> crate::Result<()> {
        let url = url::Url::parse(&self.gateway)?;
        if url.scheme() != "https"
            || !matches!(
                url.host_str(),
                Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
            )
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !matches!(url.path(), "" | "/")
        {
            return Err("Gateway must be local HTTPS".into());
        }
        if !self.speaker_similarity.is_finite()
            || !(0.7..=1.0).contains(&self.speaker_similarity)
            || !self.socket.is_absolute()
            || self.microphone.is_empty()
            || self.speaker.is_empty()
            || (self.display_enabled
                && (self.display_uid.is_none() || self.display_uid == Some(self.capture_uid)))
        {
            return Err("Invalid device configuration".into());
        }
        crate::domain::display::DisplayOptions::from_config(&serde_json::to_value(self)?)?;
        Ok(())
    }
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            socket: "/run/fambuddy/capture.sock".into(),
            capture_uid: 0,
            gateway: "https://127.0.0.1:5443".into(),
            credential_file: "/etc/fambuddy/agent/device.token".into(),
            ca: "/etc/fambuddy/ca.crt".into(),
            model: "/opt/fambuddy/models/vosk-model-small-en-us-0.15".into(),
            vosk_library: "/opt/fambuddy/lib/libvosk.so".into(),
            speaker_model: "/opt/fambuddy/models/vosk-model-spk-0.4".into(),
            voice_model: "/opt/fambuddy/models/en_US-ljspeech-medium.onnx".into(),
            espeak_data: "/opt/fambuddy/share/espeak-ng-data".into(),
            indicator_file: None,
            microphone: "default".into(),
            speaker: "default".into(),
            speaker_similarity: similarity(),
            voice_feedback: true,
            webrtc: false,
            turn_urls: vec![],
            display_enabled: false,
            display_uid: None,
            display_socket: None,
            camera: None,
            reading: false,
            update_status_file: Some("/run/fambuddy-updater/status.json".into()),
            update_request_file: Some("/run/fambuddy/update-request".into()),
        }
    }
}
