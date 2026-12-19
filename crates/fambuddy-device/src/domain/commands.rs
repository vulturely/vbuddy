//! Typed native command inputs and presentation outputs.
use super::deployment::{ProvisionOptions, UpgradeOptions};
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};
#[derive(Clone, Debug)]
pub struct ViewerOptions {
    pub socket: PathBuf,
    pub assets: PathBuf,
    pub port: u16,
    pub no_browser: bool,
}
#[derive(Clone, Debug)]
pub enum Command {
    Agent(PathBuf),
    Capture {
        config: PathBuf,
        enroll: bool,
    },
    /// What the listener makes of real speech for `seconds` (`listen-test`).
    ListenTest {
        config: PathBuf,
        seconds: u64,
    },
    Display(ViewerOptions),
    Synthesize {
        model: PathBuf,
        data: PathBuf,
        input: Vec<u8>,
        /// Speaker volume, 0 to 100, applied to the synthesized PCM.
        volume: u8,
    },
    Probe(SocketAddr),
    GatewayStatus(PathBuf),
    Provision {
        repo: Option<PathBuf>,
        inputs: ProvisionOptions,
    },
    Upgrade(UpgradeOptions),
    /// `install-system --auto`: install or upgrade with hardware-chosen settings.
    AutoInstall(super::hardware::AutoOptions),
    /// Turn the kiosk screen on or off on an installed Buddy.
    Screen {
        enable: bool,
    },
    /// The root updater: check for a signed release, and install it if the agent asks.
    Update {
        check_only: bool,
    },
    VerifyInstalled,
    VoiceModel {
        directory: PathBuf,
        download: bool,
    },
    InstallModels(PathBuf),
    Indicator {
        status: PathBuf,
        led: PathBuf,
    },
    Firewall {
        networks: Vec<String>,
        providers: Vec<IpAddr>,
        output: PathBuf,
    },
    BenchmarkVoice {
        directory: PathBuf,
        data: PathBuf,
    },
    BenchmarkRecognition {
        model: PathBuf,
        speaker: PathBuf,
        voice: PathBuf,
        data: PathBuf,
    },
}
pub enum Output {
    Silent,
    Text(String),
    Json(serde_json::Value),
    Lines(Vec<String>),
    Upgrade(super::deployment::UpgradeOutcome),
}

pub struct GatewayMaterial {
    pub credential: String,
    pub certificate: Vec<u8>,
}
