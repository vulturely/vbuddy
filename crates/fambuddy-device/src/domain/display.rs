//! Portable, bounded display contract. No platform I/O or persistent transcript.
use crate::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MAX_MESSAGES: usize = 8;
pub const MAX_TEXT_BYTES: usize = 8000;
pub const MAX_SNAPSHOT_BYTES: usize = 128 * 1024;
/// A live-view frame shown on the screen; larger frames are not shown.
pub const MAX_PREVIEW_BYTES: usize = 256 * 1024;
pub const MAX_WAKE_WORD_BYTES: usize = 64;
pub const SNAPSHOT_VERSION: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayState {
    Idle,
    Listening,
    Speaking,
    Waiting,
    Muted,
    Offline,
    Live,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Buddy,
}

/// Who turned listening off. Only a mute made at the screen can be undone there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MuteSource {
    #[default]
    None,
    Parent,
    Screen,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CameraState {
    #[default]
    Off,
    On,
    /// A parent has the live view open.
    Watching,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub version: u8,
    pub state: DisplayState,
    pub messages: Vec<Message>,
    pub wake_word: String,
    pub volume: u8,
    pub mute: MuteSource,
    pub camera: CameraState,
    /// A live-view frame is available from the `preview` action.
    pub preview: bool,
    pub network: NetworkView,
    pub theme: Theme,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

/// Wi-Fi on the screen: the network in use, the internet, and whether a parent set
/// the PIN that changing networks needs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkView {
    pub ssid: String,
    pub internet: crate::domain::network::Internet,
    pub pin_set: bool,
}

/// The only requests the screen may make; everything else on the display socket is read-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenControl {
    Mute,
    /// Clears a mute made at the screen; a parent's mute stays.
    Unmute,
    Volume(u8),
    Theme(Theme),
}

/// Preferences set at the screen, kept on the device across restarts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenPreferences {
    pub volume: Option<u8>,
    pub muted: bool,
    #[serde(default)]
    pub theme: Theme,
}

impl Snapshot {
    pub fn empty(state: DisplayState) -> Self {
        Self {
            version: SNAPSHOT_VERSION,
            state,
            messages: vec![],
            wake_word: String::new(),
            volume: 0,
            mute: MuteSource::None,
            camera: CameraState::Off,
            preview: false,
            network: NetworkView::default(),
            theme: Theme::Light,
        }
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_SNAPSHOT_BYTES {
            return Err("Display response exceeds limit".into());
        }
        let mut value: Self = serde_json::from_slice(bytes)?;
        let mut ids = std::collections::HashSet::new();
        if value.version != SNAPSHOT_VERSION
            || value.wake_word.len() > MAX_WAKE_WORD_BYTES
            || value.volume > 100
            || !(value.network.ssid.is_empty()
                || crate::domain::network::valid_ssid(&value.network.ssid))
            || value.messages.len() > MAX_MESSAGES
            || value.messages.iter().any(|m| {
                m.id.is_empty()
                    || m.id.len() > 128
                    || !ids.insert(&m.id)
                    || m.text.len() > MAX_TEXT_BYTES
            })
        {
            return Err("Invalid display snapshot".into());
        }
        if matches!(
            value.state,
            DisplayState::Muted | DisplayState::Offline | DisplayState::Live
        ) {
            value.messages.clear();
        }
        Ok(value)
    }
}

#[derive(Clone, Debug)]
pub struct DisplayOptions {
    pub enabled: bool,
    pub uid: Option<u32>,
    pub socket: PathBuf,
}

impl DisplayOptions {
    pub fn from_config(config: &serde_json::Value) -> Result<Self> {
        let enabled = match config.get("display_enabled") {
            None => false,
            Some(v) => v.as_bool().ok_or("display_enabled must be a boolean")?,
        };
        let mut result = Self {
            enabled,
            uid: None,
            socket: PathBuf::new(),
        };
        if !enabled {
            return Ok(result);
        }
        let uid = config
            .get("display_uid")
            .and_then(|v| v.as_u64())
            .filter(|v| *v <= u32::MAX as u64)
            .ok_or("A configured display UID is required")? as u32;
        let capture_uid = config
            .get("capture_uid")
            .and_then(|v| v.as_u64())
            .ok_or("Capture UID required")?;
        if u64::from(uid) == capture_uid {
            return Err("Display UID must differ from capture UID".into());
        }
        let capture = PathBuf::from(
            config
                .get("socket")
                .and_then(|v| v.as_str())
                .ok_or("Capture socket required")?,
        );
        let socket = match config.get("display_socket").filter(|v| !v.is_null()) {
            Some(v) => PathBuf::from(v.as_str().ok_or("Invalid display socket")?),
            None => capture.with_file_name("display.sock"),
        };
        let unsafe_components = |p: &std::path::Path| {
            p.components().any(|c| {
                matches!(
                    c,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                )
            })
        };
        if !capture.is_absolute()
            || !socket.is_absolute()
            || unsafe_components(&capture)
            || unsafe_components(&socket)
            || socket == capture
            || socket.parent() != capture.parent()
        {
            return Err(
                "Display socket must be a separate sibling in the private runtime directory".into(),
            );
        }
        result.uid = Some(uid);
        result.socket = socket;
        Ok(result)
    }
}
