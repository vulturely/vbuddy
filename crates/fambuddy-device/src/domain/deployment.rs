//! Installation records and reviewed deployment inputs, independent of platform I/O.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, net::IpAddr, path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Account {
    pub uid: u32,
    pub gid: u32,
}
#[derive(Clone, Debug)]
pub struct InstallationPaths {
    pub root: PathBuf,
    pub application: PathBuf,
    pub units: PathBuf,
    pub backups: PathBuf,
    pub lock: PathBuf,
    /// Where the system's `proc`, `sys` and `etc` trees are: `/` on a device.
    pub system: PathBuf,
}
impl Default for InstallationPaths {
    fn default() -> Self {
        Self {
            root: "/etc/fambuddy".into(),
            application: "/opt/fambuddy".into(),
            units: "/etc/systemd/system".into(),
            backups: "/var/backups/fambuddy".into(),
            lock: "/run/fambuddy-upgrade.lock".into(),
            system: "/".into(),
        }
    }
}
#[derive(Clone, Debug)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub timeout: Duration,
    pub allow_failure: bool,
    pub stdin: Option<Vec<u8>>,
}
impl CommandSpec {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: vec![],
            cwd: None,
            timeout: Duration::from_secs(60),
            allow_failure: false,
            stdin: None,
        }
    }
    pub fn arg(mut self, value: impl Into<String>) -> Self {
        self.args.push(value.into());
        self
    }
    pub fn with_timeout(mut self, seconds: u64) -> Self {
        self.timeout = Duration::from_secs(seconds);
        self
    }
    pub fn unchecked(mut self) -> Self {
        self.allow_failure = true;
        self
    }
}
#[derive(Clone, Debug)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Udp,
    Tcp,
}
impl Transport {
    pub fn name(self) -> &'static str {
        match self {
            Self::Udp => "udp",
            Self::Tcp => "tcp",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TurnEndpoint {
    pub address: IpAddr,
    pub port: u16,
    pub transport: Transport,
}
#[derive(Clone, Debug, Default)]
pub struct MediaOptions {
    pub relay_origin: Option<String>,
    pub turn_urls: Option<Vec<String>>,
    pub camera_device: Option<String>,
}
#[derive(Clone, Debug)]
pub struct ProvisionOptions {
    pub interface: Option<String>,
    pub address: String,
    pub lan: String,
    pub hostname: String,
    pub app_origin: String,
    pub media: MediaOptions,
    /// Settings chosen from the detected hardware (`install-system --auto`).
    pub hardware: Option<super::hardware::HardwareSettings>,
    /// `--role` (`install-system`): `None` installs a Buddy, and on an upgrade through
    /// `--auto` keeps the installed role.
    pub role: Option<Role>,
}
#[derive(Clone, Debug)]
pub struct UpgradeOptions {
    pub repo: PathBuf,
    pub hub_binary: PathBuf,
    pub device_binary: PathBuf,
    pub models: PathBuf,
    pub app_origin: String,
    pub networks: Vec<String>,
    pub media: MediaOptions,
    /// Settings chosen from the detected hardware (`install-system --auto`).
    pub hardware: Option<super::hardware::HardwareSettings>,
    /// `--role`: the installed role is kept, and a different one is refused.
    pub role: Option<Role>,
}
#[derive(Clone, Debug)]
pub struct StageApplication {
    pub destination: PathBuf,
    pub repo: PathBuf,
    pub hub_binary: PathBuf,
    pub device_binary: PathBuf,
    pub models: PathBuf,
    pub previous: Option<PathBuf>,
    pub owner: Account,
}
#[derive(Clone, Debug)]
pub struct PrivateFile {
    pub path: PathBuf,
    pub body: Vec<u8>,
    pub owner: Account,
    pub mode: u32,
}
#[derive(Clone, Debug)]
pub struct UnitBackup {
    pub path: PathBuf,
    pub existed: bool,
    pub backup: PathBuf,
}
pub type ConfigurationFiles = BTreeMap<String, String>;
#[derive(Clone, Debug)]
pub struct UpgradeOutcome {
    pub backup: PathBuf,
    pub message: String,
    /// Kept sound devices moved to a name that survives card renumbering, for the
    /// administrator: "microphone plughw:2,0 is now plughw:CARD=C920,DEV=0".
    pub devices: Vec<String>,
}
/// The speaker a manual (not `--auto`) installation configures.
pub const DEFAULT_SPEAKER: &str = "plughw:0,0";
/// The parent app a one-command install pairs with when the administrator names none.
/// Swavan's hosted app; `--app-origin` installs against any other HTTPS origin.
pub const DEFAULT_APP_ORIGIN: &str = "https://vulture.swavan.com";
pub const VOICE_MODEL: &str = "en_US-ljspeech-medium.onnx";
pub const VOICE_ARTIFACTS: [(&str, &str); 2] = [
    (
        VOICE_MODEL,
        "6f52a751e2349abe7a76735eb09dc1875298c77ea2342ffd2fef79ff81b87f22",
    ),
    (
        "en_US-ljspeech-medium.onnx.json",
        "141d612cc0a95ed7efc1ca936b845c2364967f2e9217c5dbfcf69fc4d6c65860",
    ),
];
pub const VOSK_ARTIFACTS: [(&str, &str); 2] = [
    (
        "vosk-model-small-en-us-0.15",
        "30f26242c4eb449f948e42cb302dd7a686cb29a3423a8367f99ff41780942498",
    ),
    (
        "vosk-model-spk-0.4",
        "a74d8f51144484813e16af689bb0f916b7a111e2347f467c4933c1166097b5a7",
    ),
];
/// What an installation is: the voice Buddy, or a Sibling (a headless Buddy running only
/// the hub and the on-device AI server, with no microphone, speaker, camera or screen).
/// The hub reads it from `hub.env` (`FAMBUDDY_ROLE`); an installation without the line
/// is a Buddy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Buddy,
    Sibling,
}
/// The `hub.env` variable that names the role.
pub const ROLE_VARIABLE: &str = "FAMBUDDY_ROLE";
impl Role {
    /// `--role buddy` or `--role sibling`; anything else is refused.
    pub fn parse(value: &str) -> crate::Result<Self> {
        match value {
            "buddy" => Ok(Self::Buddy),
            "sibling" => Ok(Self::Sibling),
            _ => Err("Unknown role: choose --role buddy or --role sibling".into()),
        }
    }
    pub const fn name(self) -> &'static str {
        match self {
            Self::Buddy => "buddy",
            Self::Sibling => "sibling",
        }
    }
    /// The installed role from the text of `hub.env`: a Buddy without the line.
    pub fn from_environment(environment: &str) -> crate::Result<Self> {
        let prefix = format!("{ROLE_VARIABLE}=");
        environment
            .lines()
            .find_map(|line| line.strip_prefix(prefix.as_str()))
            .map_or(Ok(Self::Buddy), |value| {
                Self::parse(value.trim().trim_matches(['\'', '"']))
                    .map_err(|_| "Unknown FAMBUDDY_ROLE in hub.env".into())
            })
    }
    /// The installed role, kept on upgrade: a different requested role is refused.
    pub fn keep(self, requested: Option<Self>) -> crate::Result<Self> {
        match requested {
            Some(role) if role != self => Err(format!(
                "Changing the role needs a fresh install: this device is installed as a {}",
                self.name()
            )
            .into()),
            _ => Ok(self),
        }
    }
    /// The services an upgrade stops, replaces and starts again.
    pub const fn services(self) -> &'static [&'static str] {
        match self {
            Self::Buddy => &["fambuddy-agent.service", "fambuddy-hub.service"],
            Self::Sibling => &["fambuddy-hub.service"],
        }
    }
    /// The services started at boot (the on-device AI service is enabled on its own).
    pub const fn boot(self) -> &'static [&'static str] {
        match self {
            Self::Buddy => &[
                "fambuddy-firewall.service",
                "fambuddy-hub.service",
                "fambuddy-agent.service",
            ],
            Self::Sibling => &["fambuddy-firewall.service", "fambuddy-hub.service"],
        }
    }
}
