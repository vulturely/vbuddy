//! What a Raspberry Pi has, what FamBuddy turns on for it and why. Parsers read the
//! recorded text of `/proc`, `/sys`, `aplay -l`, `v4l2-ctl` and friends; no platform I/O.
use serde_json::{json, Map, Value};
use std::path::PathBuf;

/// The smallest memory that runs the screen next to speech recognition.
pub const SCREEN_MEMORY_MIB: u64 = 1024;
/// The smallest memory allowed to run on-device AI.
pub const LOCAL_AI_MEMORY_MIB: u64 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    /// An I2S DAC or amplifier on the GPIO header (HAT, MAX98357A, HiFiBerry, ...).
    I2s,
    Usb,
    Hdmi,
    Headphones,
    Other,
}
/// One ALSA PCM device, as `aplay -l` / `arecord -l` list it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundCard {
    pub card: u32,
    pub id: String,
    pub name: String,
    pub device: u32,
    pub description: String,
}
const I2S_IDS: [&str; 12] = [
    "sndrpi",
    "hifiberry",
    "iqaudio",
    "max98357",
    "voicehat",
    "googlevoicehat",
    "seeed",
    "wm8960",
    "respeaker",
    "audioinjector",
    "justboom",
    "allo",
];
impl SoundCard {
    pub fn kind(&self) -> CardKind {
        let id = self.id.to_ascii_lowercase();
        if id.starts_with("vc4hdmi") || self.name.contains("HDMI") {
            CardKind::Hdmi
        } else if id == "headphones" || self.name.contains("Headphones") {
            CardKind::Headphones
        } else if self.description.contains("USB Audio") || self.name.contains("USB") {
            CardKind::Usb
        } else if self.description.to_ascii_lowercase().contains("i2s")
            || I2S_IDS.iter().any(|prefix| id.starts_with(prefix))
        {
            CardKind::I2s
        } else {
            CardKind::Other
        }
    }
    /// The ALSA name, by card id rather than number so it survives renumbering.
    pub fn alsa(&self) -> String {
        format!("plughw:CARD={},DEV={}", self.id, self.device)
    }
}
/// `card 0: MAX98357A [MAX98357A], device 0: bcm2835-i2s-HiFi HiFi-0 [...]`
pub fn sound_cards(listing: &str) -> Vec<SoundCard> {
    listing
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("card ")?;
            let (card, rest) = rest.split_once(": ")?;
            let (id, rest) = rest.split_once(" [")?;
            let (name, rest) = rest.split_once("], device ")?;
            let (device, description) = rest.split_once(": ")?;
            Some(SoundCard {
                card: card.trim().parse().ok()?,
                id: id.trim().to_owned(),
                name: name.to_owned(),
                device: device.trim().parse().ok()?,
                description: description.trim().to_owned(),
            })
        })
        .filter(|card| {
            !card.id.is_empty()
                && card
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
        .collect()
}
/// Memory in MiB from the board revision code in `/proc/cpuinfo` (exact for every
/// new-style Pi revision), else `MemTotal` rounded up to the next memory size, because
/// the kernel and GPU keep part of it.
pub fn memory_mib(cpuinfo: &str, meminfo: &str) -> Option<u64> {
    let revision = cpuinfo.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "Revision")
            .then(|| u32::from_str_radix(value.trim(), 16).ok())
            .flatten()
    });
    if let Some(code) = revision.filter(|code| code & (1 << 23) != 0) {
        return Some(256 << ((code >> 20) & 7));
    }
    let kib = meminfo.lines().find_map(|line| {
        line.strip_prefix("MemTotal:")?
            .trim()
            .strip_suffix("kB")?
            .trim()
            .parse::<u64>()
            .ok()
    })?;
    let mib = kib / 1024;
    Some(
        (8..=14)
            .map(|shift| 1u64 << shift)
            .find(|size| *size >= mib)
            .unwrap_or(mib),
    )
}
/// The device-tree model, without its trailing NUL.
pub fn board_model(text: &str) -> String {
    let model = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if model.is_empty() {
        "an unknown board".into()
    } else {
        model.to_owned()
    }
}
/// USB video groups from `v4l2-ctl --list-devices`: the group title and its
/// `/dev/videoN` nodes. Platform codecs and the ISP are not cameras and are skipped.
pub fn usb_video_groups(listing: &str) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = vec![];
    for line in listing.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            groups.push((line.trim().trim_end_matches(':').to_owned(), vec![]));
        } else if let Some((_, nodes)) = groups.last_mut() {
            let node = line.trim();
            if valid_video_node(node) {
                nodes.push(node.to_owned());
            }
        }
    }
    groups
        .into_iter()
        .filter(|(title, nodes)| title.contains("(usb-") && !nodes.is_empty())
        .collect()
}
pub fn valid_video_node(node: &str) -> bool {
    node.strip_prefix("/dev/video")
        .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
}
/// True when `v4l2-ctl --info` lists single-planar "Video Capture" among the node's own
/// capabilities ("Device Caps"), not just the driver's.
pub fn captures_video(info: &str) -> bool {
    let mut device = false;
    for line in info.lines() {
        let text = line.trim();
        if text.starts_with("Device Caps") {
            device = true;
        } else if device && text.contains(" : ") {
            break;
        } else if device && text == "Video Capture" {
            return true;
        }
    }
    false
}
/// Camera names from `rpicam-hello --list-cameras`: `0 : imx708 [4608x2592 ...] (...)`.
pub fn libcamera_cameras(listing: &str) -> Vec<String> {
    listing
        .lines()
        .filter_map(|line| {
            let (index, rest) = line.trim().split_once(" : ")?;
            index.parse::<u32>().ok()?;
            Some(rest.split_whitespace().next()?.to_owned())
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub device: String,
    pub name: String,
}
/// Everything detected on the board, recorded before anything is decided.
#[derive(Clone, Debug, Default)]
pub struct HardwareFacts {
    pub model: String,
    pub memory_mib: u64,
    pub playback: Vec<SoundCard>,
    pub capture: Vec<SoundCard>,
    pub cameras: Vec<Camera>,
    /// Ribbon-cable cameras reachable only through libcamera.
    pub pi_cameras: Vec<String>,
    /// Connected display connectors, such as `HDMI-A-1`.
    pub displays: Vec<String>,
    /// NetworkManager runs and manages a Wi-Fi device.
    pub network_manager: bool,
    /// The CPU has the Armv8.2 dot-product instructions the faster AI server build needs.
    pub dot_product: bool,
    /// The release carries the screen's built files.
    pub screen_assets: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenChoice {
    Auto,
    On,
    Off,
}
/// One decision and the reason shown to the person installing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice<T> {
    pub value: T,
    pub reason: String,
}
fn choice<T>(value: T, reason: impl Into<String>) -> Choice<T> {
    Choice {
        value,
        reason: reason.into(),
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardwarePlan {
    /// ALSA playback device; `default` when none was found.
    pub speaker: Choice<String>,
    /// ALSA capture device; `default` when none was found.
    pub microphone: Choice<String>,
    pub camera: Choice<Option<String>>,
    pub screen: Choice<bool>,
    pub wifi: Choice<bool>,
    pub local_ai: Choice<bool>,
    /// Reading a page held up to the camera: wherever there is a camera.
    pub reading: Choice<bool>,
}
/// Memory as people say it: "512 MB", "4 GB".
pub fn memory_label(mib: u64) -> String {
    if mib >= 1024 {
        format!("{} GB", mib / 1024)
    } else {
        format!("{mib} MB")
    }
}
fn speaker(facts: &HardwareFacts) -> Choice<String> {
    let first = |kind| facts.playback.iter().find(|card| card.kind() == kind);
    if let Some(card) = first(CardKind::I2s) {
        return choice(card.alsa(), format!("I2S amplifier/DAC {}", card.name));
    }
    if let Some(card) = first(CardKind::Usb) {
        return choice(card.alsa(), format!("USB audio {}", card.name));
    }
    let hdmi = facts
        .playback
        .iter()
        .filter(|card| card.kind() == CardKind::Hdmi)
        .collect::<Vec<_>>();
    if !hdmi.is_empty() && !facts.displays.is_empty() {
        // vc4hdmi0 plays on HDMI-A-1, vc4hdmi1 on HDMI-A-2.
        let card = hdmi
            .iter()
            .find(|card| {
                card.id
                    .strip_prefix("vc4hdmi")
                    .and_then(|n| n.parse::<u32>().ok())
                    .is_some_and(|n| facts.displays.contains(&format!("HDMI-A-{}", n + 1)))
            })
            .unwrap_or(&hdmi[0]);
        return choice(
            card.alsa(),
            format!("HDMI audio on the connected screen ({})", card.name),
        );
    }
    if let Some(card) = first(CardKind::Headphones) {
        return choice(card.alsa(), "the 3.5 mm headphone jack");
    }
    if let Some(card) = hdmi.first() {
        return choice(
            card.alsa(),
            format!(
                "HDMI audio ({}); connect a screen or speaker to hear Buddy",
                card.name
            ),
        );
    }
    match facts.playback.first() {
        Some(card) => choice(card.alsa(), format!("sound card {}", card.name)),
        None => choice(
            "default".to_owned(),
            "no speaker found; connect one and run the installer again with --redetect",
        ),
    }
}
fn microphone(facts: &HardwareFacts) -> Choice<String> {
    match facts.capture.first() {
        Some(card) => choice(card.alsa(), format!("{} ({})", card.name, card.description)),
        None => choice(
            "default".to_owned(),
            "no microphone found; Buddy cannot listen until you connect a USB microphone and run the installer again with --redetect",
        ),
    }
}
fn camera(facts: &HardwareFacts) -> Choice<Option<String>> {
    if let Some(camera) = facts.cameras.first() {
        return choice(Some(camera.device.clone()), camera.name.clone());
    }
    match facts.pi_cameras.first() {
        Some(name) => choice(
            None,
            format!("Raspberry Pi camera {name} found, but the Buddy camera needs a USB (UVC) webcam for now; camera features stay off"),
        ),
        None => choice(None, "no camera found; camera features stay off"),
    }
}
fn screen(facts: &HardwareFacts, requested: ScreenChoice) -> Choice<bool> {
    if requested == ScreenChoice::Off {
        return choice(false, "turned off with --no-screen");
    }
    if !facts.screen_assets {
        return choice(false, "this release has no screen files");
    }
    if requested == ScreenChoice::On {
        return choice(true, "turned on with --screen");
    }
    if facts.displays.is_empty() {
        return choice(
            false,
            "no screen connected; Buddy is voice-only (connect one and run again with --redetect)",
        );
    }
    if facts.memory_mib < SCREEN_MEMORY_MIB {
        return choice(
            false,
            format!(
                "{} RAM is too little for the screen next to speech; Buddy is voice-only (--screen forces it)",
                memory_label(facts.memory_mib)
            ),
        );
    }
    choice(
        true,
        format!("screen connected on {}", facts.displays.join(", ")),
    )
}
/// The decisions for detected hardware; an explicit screen choice wins over detection.
pub fn plan(facts: &HardwareFacts, requested: ScreenChoice) -> HardwarePlan {
    let screen = screen(facts, requested);
    let wifi = if !screen.value {
        choice(false, "needs the screen")
    } else if !facts.network_manager {
        choice(
            false,
            "NetworkManager does not manage Wi-Fi here; change Wi-Fi with the system tools",
        )
    } else {
        choice(
            true,
            "NetworkManager manages Wi-Fi; changes need the parent's screen PIN",
        )
    };
    let local_ai = if facts.memory_mib >= LOCAL_AI_MEMORY_MIB {
        choice(true, format!("{} RAM", memory_label(facts.memory_mib)))
    } else {
        choice(
            false,
            format!(
                "needs 4 GB RAM; this Pi has {}",
                memory_label(facts.memory_mib)
            ),
        )
    };
    let camera = camera(facts);
    let reading = if camera.value.is_some() {
        choice(
            true,
            "the camera can read a page; needs a FamBuddy license with On-device AI and the camera turned on",
        )
    } else {
        choice(false, "needs a camera")
    };
    HardwarePlan {
        speaker: speaker(facts),
        microphone: microphone(facts),
        camera,
        screen,
        wifi,
        local_ai,
        reading,
    }
}
impl HardwarePlan {
    /// The hardware these settings were chosen for, kept in agent.json to notice changes.
    pub fn record(&self, facts: &HardwareFacts) -> Value {
        json!({
            "model": facts.model,
            "memory_mib": facts.memory_mib,
            "speaker": self.speaker.value,
            "microphone": self.microphone.value,
            "camera": self.camera.value,
            "display": !facts.displays.is_empty(),
        })
    }
}

/// The settings to write, and how far they may replace what is installed.
#[derive(Clone, Debug, PartialEq)]
pub struct HardwareSettings {
    pub speaker: String,
    pub microphone: String,
    pub camera: Option<String>,
    /// The screen account's UID when the screen is on.
    pub display: Option<u32>,
    pub local_ai: bool,
    /// The text reader for reading with the camera is installed and checked.
    pub reading: bool,
    /// Set up the on-device AI service: allowed here, in the release, and its model
    /// verified. `None` leaves it off (or turns it off on `--redetect`).
    pub ai: Option<super::local_ai::AiServer>,
    pub record: Value,
    /// A fresh install, or `--redetect`: detected settings replace installed ones.
    pub replace: bool,
    /// `--screen` / `--no-screen`: the screen setting is replaced even on upgrade.
    pub screen_chosen: bool,
}
/// Merge into agent.json. Without `replace`, every installed setting is kept; only
/// missing ones are added.
pub fn apply_agent(agent: &mut Map<String, Value>, settings: &HardwareSettings) {
    let replace = settings.replace;
    if replace || !agent.contains_key("speaker") {
        agent.insert("speaker".into(), settings.speaker.clone().into());
    }
    if replace || !agent.contains_key("local_ai") {
        agent.insert("local_ai".into(), settings.local_ai.into());
    }
    // Not a choice: what this run installed and checked.
    agent.insert("reading".into(), settings.reading.into());
    if replace || !agent.contains_key("hardware") {
        agent.insert("hardware".into(), settings.record.clone());
    }
    if replace || settings.screen_chosen {
        agent.insert("display_enabled".into(), settings.display.is_some().into());
        match settings.display {
            Some(uid) => agent.insert("display_uid".into(), uid.into()),
            None => agent.remove("display_uid"),
        };
    }
}
/// Set the capture service's microphone and camera (fresh install or `--redetect`).
pub fn apply_capture(capture: &mut Map<String, Value>, settings: &HardwareSettings) {
    capture.insert("microphone".into(), settings.microphone.clone().into());
    match &settings.camera {
        Some(device) => capture.insert("camera_device".into(), device.clone().into()),
        None => capture.remove("camera_device"),
    };
}
/// What differs between the hardware the installed settings were chosen for and now.
pub fn changes(installed: &Value, current: &Value) -> Vec<String> {
    let Some(previous) = installed.get("hardware").and_then(Value::as_object) else {
        return vec![];
    };
    let Some(now) = current.as_object() else {
        return vec![];
    };
    now.iter()
        .filter(|(key, value)| previous.get(*key) != Some(value))
        .map(|(key, value)| {
            format!(
                "{key}: {} -> {value}",
                previous.get(key).unwrap_or(&Value::Null)
            )
        })
        .collect()
}

/// `install-system --auto`: install or upgrade, whichever the device needs, and choose
/// the settings from the hardware.
#[derive(Clone, Debug)]
pub struct AutoOptions {
    pub repo: PathBuf,
    pub provision: super::deployment::ProvisionOptions,
    /// Trusted LANs for an upgrade (`--lan`, repeatable); empty reuses the installed ones.
    pub networks: Vec<String>,
    pub screen: ScreenChoice,
    pub redetect: bool,
    /// `--enable-listening` (`Some(true)`) or `--disable-listening` (`Some(false)`): the
    /// administrator's explicit choice to run the microphone service; `None` keeps it.
    pub listening: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Playback,
    Capture,
}
/// The card and device an ALSA name opens: `plughw:CARD=C920,DEV=0`, `hw:2,0`,
/// `plughw:1`. `default` (or a name for a card no longer listed) is the
/// lowest-numbered listed card, as ALSA's default is.
pub fn alsa_device(name: &str, cards: &[SoundCard]) -> Option<(u32, u32)> {
    let lowest = || {
        cards
            .iter()
            .min_by_key(|card| (card.card, card.device))
            .map(|card| (card.card, card.device))
    };
    let Some((_, arguments)) = name.split_once(':') else {
        return lowest();
    };
    let mut card = None;
    let mut device = 0;
    for (index, argument) in arguments.split(',').enumerate() {
        let (key, value) = argument.split_once('=').unwrap_or(if index == 0 {
            ("CARD", argument)
        } else {
            ("DEV", argument)
        });
        match key {
            "CARD" => {
                card = value.parse::<u32>().ok().or_else(|| {
                    cards
                        .iter()
                        .find(|listed| listed.id == value)
                        .map(|listed| listed.card)
                })
            }
            "DEV" => match value.parse() {
                Ok(value) => device = value,
                Err(_) => return lowest(),
            },
            _ => {}
        }
    }
    match card {
        Some(card) if cards.iter().any(|l| l.card == card && l.device == device) => {
            Some((card, device))
        }
        _ => lowest(),
    }
}
/// A kept ALSA name, made to survive card renumbering: a name with a card number
/// (`plughw:2,0`, `hw:CARD=2,DEV=0`) becomes that card's id (`plughw:CARD=C920,DEV=0`)
/// while the number lists that device, and `None` when it no longer does. Names by id,
/// `default` and anything that is not `prefix:card[,device]` come back unchanged.
pub fn stable_alsa(name: &str, cards: &[SoundCard]) -> Option<String> {
    let Some((prefix, arguments)) = name.split_once(':') else {
        return Some(name.to_owned());
    };
    let mut card = None;
    let mut device = 0;
    for (index, argument) in arguments.split(',').enumerate() {
        let (key, value) = argument.split_once('=').unwrap_or(if index == 0 {
            ("CARD", argument)
        } else {
            ("DEV", argument)
        });
        match key {
            "CARD" => match value.parse::<u32>() {
                Ok(number) => card = Some(number),
                Err(_) => return Some(name.to_owned()),
            },
            "DEV" => match value.parse() {
                Ok(value) => device = value,
                Err(_) => return Some(name.to_owned()),
            },
            _ => return Some(name.to_owned()),
        }
    }
    let card = card?;
    cards
        .iter()
        .find(|listed| listed.card == card && listed.device == device)
        .map(|listed| format!("{prefix}:CARD={},DEV={device}", listed.id))
}
/// A systemd drop-in that lets a service open exactly one ALSA PCM device and its
/// card's control node, or no sound device when none is found.
pub fn audio_sandbox(name: &str, cards: &[SoundCard], direction: Direction) -> String {
    let mut body = "[Service]\n".to_owned();
    if let Some((card, device)) = alsa_device(name, cards) {
        let suffix = match direction {
            Direction::Playback => 'p',
            Direction::Capture => 'c',
        };
        body.push_str(&format!(
            "DeviceAllow=/dev/snd/controlC{card} rw\nDeviceAllow=/dev/snd/pcmC{card}D{device}{suffix} rw\n"
        ));
    }
    body
}
