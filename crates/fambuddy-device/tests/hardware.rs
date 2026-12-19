//! The Raspberry Pi support matrix: recorded hardware from real boards goes through the
//! detection service and the domain decides what each model gets, and why.
use fambuddy_device::{
    application::{ports::deployment::DeploymentHost, services::deployment::hardware},
    domain::{deployment::*, hardware::*},
    repositories::configuration::FileConfigurationRepository,
    Result,
};
use serde_json::{json, Map, Value};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    net::IpAddr,
    path::{Path, PathBuf},
};

#[path = "support/hardware.rs"]
mod support;

struct Recorded {
    outputs: BTreeMap<String, Vec<u8>>,
    network_manager: bool,
    programs: bool,
    commands: RefCell<Vec<String>>,
}
impl DeploymentHost for Recorded {
    fn choose_network(&self, _: &[String]) -> Result<usize> {
        Err("not used".into())
    }
    fn run(&self, command: &CommandSpec) -> Result<CommandOutput> {
        let line = std::iter::once(command.program.as_str())
            .chain(command.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        self.commands.borrow_mut().push(line.clone());
        if line == "systemctl is-active --quiet NetworkManager.service" {
            return Ok(CommandOutput {
                success: self.network_manager,
                stdout: vec![],
                stderr: vec![],
            });
        }
        match self.outputs.get(&line) {
            Some(stdout) => Ok(CommandOutput {
                success: true,
                stdout: stdout.clone(),
                stderr: vec![],
            }),
            None => Err(format!("unrecorded command {line}").into()),
        }
    }
    fn resolve(&self, _: &str, _: u16, _: Transport) -> Result<Vec<IpAddr>> {
        Err("not used".into())
    }
    fn account(&self, _: &str) -> Result<Account> {
        Err("not used".into())
    }
    fn effective_uid(&self) -> u32 {
        0
    }
    fn random_key(&self) -> Result<[u8; 32]> {
        Err("not used".into())
    }
    fn available(&self, _: &str) -> bool {
        self.programs
    }
}
struct Board {
    _temp: tempfile::TempDir,
    system: PathBuf,
    host: Recorded,
}
fn board(name: &str) -> Board {
    let temp = tempfile::tempdir().unwrap();
    let system = temp.path().join("system");
    support::install_system(name, &system);
    Board {
        host: Recorded {
            outputs: support::outputs(name, &system),
            network_manager: std::fs::read(support::profile(name).join("networkmanager"))
                .unwrap()
                .starts_with(b"active"),
            programs: true,
            commands: RefCell::new(vec![]),
        },
        system,
        _temp: temp,
    }
}
fn detect(board: &Board) -> HardwareFacts {
    hardware::detect(
        &FileConfigurationRepository,
        &board.host,
        &board.system,
        true,
    )
    .unwrap()
}

#[test]
fn pi5_with_i2s_amplifier_usb_webcam_and_hdmi_gets_everything() {
    // The owner's Buddy: MAX98357A amplifier, Logitech C920, one HDMI screen.
    let board = board("pi5-4gb");
    let facts = detect(&board);
    assert_eq!(facts.model, "Raspberry Pi 5 Model B Rev 1.0");
    assert_eq!(facts.memory_mib, 4096);
    assert_eq!(
        facts
            .playback
            .iter()
            .map(|card| (card.card, card.kind()))
            .collect::<Vec<_>>(),
        [(0, CardKind::I2s), (1, CardKind::Hdmi), (3, CardKind::Hdmi)]
    );
    assert_eq!(
        facts.cameras,
        [Camera {
            device: "/dev/video0".into(),
            name: "HD Pro Webcam C920 (usb-xhci-hcd.0-1)".into()
        }]
    );
    assert!(facts.pi_cameras.is_empty());
    assert_eq!(facts.displays, ["HDMI-A-1"]);
    assert!(facts.network_manager);
    let plan = plan(&facts, ScreenChoice::Auto);
    assert_eq!(plan.speaker.value, "plughw:CARD=MAX98357A,DEV=0");
    assert!(plan.speaker.reason.contains("I2S"));
    assert_eq!(plan.microphone.value, "plughw:CARD=C920,DEV=0");
    assert_eq!(plan.camera.value.as_deref(), Some("/dev/video0"));
    assert!(plan.screen.value, "{}", plan.screen.reason);
    assert!(plan.screen.reason.contains("HDMI-A-1"));
    assert!(plan.wifi.value);
    assert!(plan.local_ai.value);
    // The webcam can read a page, so the text reader is planned.
    assert!(plan.reading.value);
    assert!(plan.reading.reason.contains("On-device AI"));
    // The Pi 5's Cortex-A76 has the dot-product instructions for the faster AI server.
    assert!(facts.dot_product);
    assert_eq!(
        plan.record(&facts),
        json!({"model":"Raspberry Pi 5 Model B Rev 1.0","memory_mib":4096,"speaker":"plughw:CARD=MAX98357A,DEV=0","microphone":"plughw:CARD=C920,DEV=0","camera":"/dev/video0","display":true})
    );
    // The video1 metadata node and the HEVC decoder are not cameras.
    assert!(!board
        .host
        .commands
        .borrow()
        .iter()
        .any(|line| line.contains("/dev/video1") || line.contains("/dev/video19")));
}

#[test]
fn pi4_2gb_with_usb_speakerphone_and_no_screen_is_voice_only() {
    let board = board("pi4-2gb");
    let facts = detect(&board);
    assert_eq!(facts.memory_mib, 2048);
    assert!(facts.cameras.is_empty());
    assert_eq!(facts.pi_cameras, ["imx708"]);
    assert!(facts.displays.is_empty());
    let plan = plan(&facts, ScreenChoice::Auto);
    assert_eq!(plan.speaker.value, "plughw:CARD=USB,DEV=0");
    assert!(plan.speaker.reason.contains("USB audio Jabra"));
    assert_eq!(plan.microphone.value, "plughw:CARD=USB,DEV=0");
    assert_eq!(plan.camera.value, None);
    assert!(plan.camera.reason.contains("imx708"));
    assert!(plan.camera.reason.contains("USB (UVC) webcam"));
    assert!(!plan.screen.value);
    assert!(plan.screen.reason.contains("no screen connected"));
    assert!(!plan.wifi.value);
    assert!(!plan.local_ai.value);
    assert!(plan.local_ai.reason.contains("2 GB"));
    // A ribbon camera alone is no camera here: no text reader.
    assert!(!plan.reading.value);
    assert_eq!(plan.reading.reason, "needs a camera");
    // The Pi 4's Cortex-A72 does not.
    assert!(!facts.dot_product);
    // --screen forces it even without a monitor; --no-screen always wins.
    assert!(plan_with(&facts, ScreenChoice::On).screen.value);
    assert!(!plan_with(&facts, ScreenChoice::Off).screen.value);
}
fn plan_with(facts: &HardwareFacts, screen: ScreenChoice) -> HardwarePlan {
    plan(facts, screen)
}

#[test]
fn pi3b_plus_1gb_with_hdmi_audio_only_gets_the_screen_but_no_microphone() {
    let board = board("pi3bplus-1gb");
    let facts = detect(&board);
    assert_eq!(facts.memory_mib, 1024);
    assert!(facts.capture.is_empty());
    assert_eq!(facts.displays, ["HDMI-A-1"]);
    let plan = plan(&facts, ScreenChoice::Auto);
    assert_eq!(plan.speaker.value, "plughw:CARD=vc4hdmi,DEV=0");
    assert!(plan.speaker.reason.contains("connected screen"));
    assert_eq!(plan.microphone.value, "default");
    assert!(plan.microphone.reason.contains("no microphone"));
    assert_eq!(plan.camera.value, None);
    assert!(plan.screen.value);
    assert!(plan.wifi.value);
    assert!(!plan.local_ai.value);
}

#[test]
fn pi_zero_2w_512mb_stays_voice_only_even_with_a_screen_attached() {
    let board = board("zero2w-512mb");
    let facts = detect(&board);
    assert_eq!(facts.memory_mib, 512);
    assert_eq!(facts.displays, ["HDMI-A-1"]);
    let plan = plan(&facts, ScreenChoice::Auto);
    assert_eq!(plan.speaker.value, "plughw:CARD=seeed2micvoicec,DEV=0");
    assert!(plan.speaker.reason.contains("I2S"));
    assert_eq!(plan.microphone.value, "plughw:CARD=seeed2micvoicec,DEV=0");
    assert!(!plan.screen.value);
    assert!(plan.screen.reason.contains("512 MB"));
    assert!(plan.screen.reason.contains("voice-only"));
    assert!(!plan.wifi.value);
    assert!(!plan.local_ai.value);
    assert_eq!(plan.camera.value, None);
    assert!(plan.camera.reason.contains("no camera"));
}

#[test]
fn missing_tools_networkmanager_and_memory_are_handled() {
    let mut board = board("pi5-4gb");
    board.host.programs = false;
    let facts = detect(&board);
    // Without v4l2-ctl, rpicam-hello or nmcli nothing is assumed to exist.
    assert!(facts.cameras.is_empty() && facts.pi_cameras.is_empty());
    assert!(!facts.network_manager);
    let plan = plan(&facts, ScreenChoice::Auto);
    assert!(plan.screen.value && !plan.wifi.value);
    assert!(plan.wifi.reason.contains("NetworkManager"));
    board.host.programs = true;
    board.host.network_manager = false;
    assert!(!detect(&board).network_manager);
    // A Wi-Fi device NetworkManager does not manage does not count.
    board.host.network_manager = true;
    board.host.outputs.insert(
        "nmcli --terse --fields TYPE,STATE device".into(),
        b"wifi:unmanaged\n".to_vec(),
    );
    assert!(!detect(&board).network_manager);
    // Without a release's screen files, the screen stays off whatever is asked.
    let facts = hardware::detect(
        &FileConfigurationRepository,
        &board.host,
        &board.system,
        false,
    )
    .unwrap();
    assert!(!plan_with(&facts, ScreenChoice::On).screen.value);
    std::fs::remove_file(board.system.join("proc/meminfo")).unwrap();
    std::fs::remove_file(board.system.join("proc/cpuinfo")).unwrap();
    assert!(hardware::detect(
        &FileConfigurationRepository,
        &board.host,
        &board.system,
        true
    )
    .is_err());
    // Failing commands read as "nothing found".
    board.host.outputs.clear();
    std::fs::write(board.system.join("proc/meminfo"), "MemTotal: 1000 kB\n").unwrap();
    let facts = hardware::detect(
        &FileConfigurationRepository,
        &board.host,
        &board.system,
        true,
    )
    .unwrap();
    assert!(facts.playback.is_empty() && facts.displays.is_empty());
    assert_eq!(facts.model, "Raspberry Pi 5 Model B Rev 1.0");
}

fn card(card: u32, id: &str, name: &str, description: &str) -> SoundCard {
    SoundCard {
        card,
        id: id.into(),
        name: name.into(),
        device: 0,
        description: description.into(),
    }
}
fn facts(playback: Vec<SoundCard>, displays: &[&str]) -> HardwareFacts {
    HardwareFacts {
        model: "test".into(),
        memory_mib: 1024,
        playback,
        displays: displays.iter().map(|d| d.to_string()).collect(),
        screen_assets: true,
        ..Default::default()
    }
}

#[test]
fn speaker_preference_falls_back_from_i2s_to_usb_hdmi_headphones_and_anything() {
    let hdmi0 = card(1, "vc4hdmi0", "vc4-hdmi-0", "MAI PCM i2s-hifi-0");
    let hdmi1 = card(2, "vc4hdmi1", "vc4-hdmi-1", "MAI PCM i2s-hifi-0");
    let jack = card(0, "Headphones", "bcm2835 Headphones", "bcm2835 Headphones");
    // HDMI audio follows the connected port.
    let chosen = plan(
        &facts(vec![hdmi0.clone(), hdmi1.clone()], &["HDMI-A-2"]),
        ScreenChoice::Auto,
    );
    assert_eq!(chosen.speaker.value, "plughw:CARD=vc4hdmi1,DEV=0");
    // Without a screen the headphone jack beats HDMI, and HDMI is the last resort.
    let chosen = plan(
        &facts(vec![hdmi0.clone(), jack.clone()], &[]),
        ScreenChoice::Auto,
    );
    assert_eq!(chosen.speaker.value, "plughw:CARD=Headphones,DEV=0");
    let chosen = plan(&facts(vec![hdmi0.clone()], &[]), ScreenChoice::Auto);
    assert_eq!(chosen.speaker.value, "plughw:CARD=vc4hdmi0,DEV=0");
    assert!(chosen.speaker.reason.contains("connect a screen"));
    let other = card(4, "Loopback", "Loopback", "Loopback PCM");
    assert_eq!(other.kind(), CardKind::Other);
    let chosen = plan(&facts(vec![other], &[]), ScreenChoice::Auto);
    assert_eq!(chosen.speaker.value, "plughw:CARD=Loopback,DEV=0");
    let chosen = plan(&facts(vec![], &[]), ScreenChoice::Auto);
    assert_eq!(chosen.speaker.value, "default");
    assert!(chosen.speaker.reason.contains("--redetect"));
    let hifiberry = card(
        0,
        "sndrpihifiberry",
        "snd_rpi_hifiberry_dac",
        "HifiBerry DAC HiFi pcm5102a-hifi-0",
    );
    assert_eq!(hifiberry.kind(), CardKind::I2s);
    let usb = card(2, "Device", "USB Audio Device", "USB Audio");
    assert_eq!(usb.kind(), CardKind::Usb);
    let chosen = plan(&facts(vec![jack, usb, hifiberry], &[]), ScreenChoice::Auto);
    assert_eq!(chosen.speaker.value, "plughw:CARD=sndrpihifiberry,DEV=0");
}

#[test]
fn recorded_text_parsers_ignore_malformed_and_unsafe_entries() {
    let cards = sound_cards(
        "card 0: Good [Good], device 2: Desc [Desc]\ncard x: Bad [Bad], device 0: D [D]\ncard 1: we;rd [Weird], device 0: D [D]\ncard 2: Short\n  Subdevices: 1/1\n",
    );
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].alsa(), "plughw:CARD=Good,DEV=2");
    // Old-style revision codes carry no memory size: MemTotal is rounded up instead.
    assert_eq!(
        memory_mib("Revision\t: 000e\n", "MemTotal: 443000 kB\n"),
        Some(512)
    );
    assert_eq!(memory_mib("", "MemTotal: 7998000 kB\n"), Some(8192));
    assert_eq!(memory_mib("", "MemTotal: 99999999 kB\n"), Some(97656));
    assert_eq!(memory_mib("Revision : e04171\n", ""), Some(16384));
    assert_eq!(memory_mib("Revision : zz\n", "MemTotal: x kB\n"), None);
    assert_eq!(board_model("\0\n"), "an unknown board");
    assert!(usb_video_groups("\n\t/dev/video0\nlonely (usb-1):\n\t/dev/media0\n").is_empty());
    assert!(!valid_video_node("/dev/video"));
    assert!(!valid_video_node("/dev/videoX"));
    assert!(!captures_video("\tCapabilities     : 0x1\n\t\tVideo Capture\n\tDevice Caps      : 0x2\n\t\tVideo Output\n\tBus info : x\n\t\tVideo Capture\n"));
    assert_eq!(
        libcamera_cameras(
            "Available cameras\n-----\n0 : imx219 [3280x2464] (/base)\n1 : ov5647\nx : nope\n"
        ),
        ["imx219", "ov5647"]
    );
}

fn settings(replace: bool, screen_chosen: bool, display: Option<u32>) -> HardwareSettings {
    HardwareSettings {
        speaker: "plughw:CARD=MAX98357A,DEV=0".into(),
        microphone: "plughw:CARD=C920,DEV=0".into(),
        camera: Some("/dev/video0".into()),
        display,
        local_ai: true,
        reading: true,
        ai: None,
        record: json!({"speaker":"plughw:CARD=MAX98357A,DEV=0","display":true}),
        replace,
        screen_chosen,
    }
}
fn object(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

#[test]
fn upgrades_keep_installed_settings_unless_redetected_or_the_screen_is_chosen() {
    let installed = json!({"speaker":"plughw:0,0","display_enabled":true,"display_uid":1001,"voice_feedback":false});
    let mut agent = object(installed.clone());
    apply_agent(&mut agent, &settings(false, false, None));
    assert_eq!(agent["speaker"], "plughw:0,0");
    assert_eq!(agent["display_enabled"], true);
    assert_eq!(agent["display_uid"], 1001);
    assert_eq!(agent["voice_feedback"], false);
    // New fields are added once.
    assert_eq!(agent["local_ai"], true);
    // Whether the text reader is ready is what this run found, never kept.
    assert_eq!(agent["reading"], true);
    let mut without = object(json!({"reading":true}));
    apply_agent(
        &mut without,
        &HardwareSettings {
            reading: false,
            ..settings(false, false, None)
        },
    );
    assert_eq!(without["reading"], false);
    assert_eq!(agent["hardware"]["display"], true);
    let mut chosen = object(installed.clone());
    apply_agent(&mut chosen, &settings(false, true, None));
    assert_eq!(chosen["display_enabled"], false);
    assert!(chosen.get("display_uid").is_none());
    assert_eq!(chosen["speaker"], "plughw:0,0");
    let mut redetected = object(installed);
    apply_agent(&mut redetected, &settings(true, false, Some(1002)));
    assert_eq!(redetected["speaker"], "plughw:CARD=MAX98357A,DEV=0");
    assert_eq!(redetected["display_uid"], 1002);
    assert_eq!(redetected["voice_feedback"], false);
    let mut capture = object(
        json!({"microphone":"plughw:2,0","camera_device":"/dev/video4","socket":"/run/fambuddy/capture.sock"}),
    );
    apply_capture(&mut capture, &settings(true, false, None));
    assert_eq!(capture["microphone"], "plughw:CARD=C920,DEV=0");
    assert_eq!(capture["camera_device"], "/dev/video0");
    let mut without = settings(true, false, None);
    without.camera = None;
    apply_capture(&mut capture, &without);
    assert!(capture.get("camera_device").is_none());
    assert_eq!(capture["socket"], "/run/fambuddy/capture.sock");
}

#[test]
fn hardware_changes_are_reported_against_the_recorded_hardware() {
    let current = json!({"speaker":"plughw:CARD=USB,DEV=0","display":false});
    assert!(changes(&json!({}), &current).is_empty());
    assert!(changes(
        &json!({"hardware":{"speaker":"plughw:CARD=USB,DEV=0","display":false}}),
        &current
    )
    .is_empty());
    assert!(changes(&json!({"hardware":{}}), &json!("x")).is_empty());
    assert_eq!(
        changes(
            &json!({"hardware":{"speaker":"plughw:CARD=MAX98357A,DEV=0","display":false}}),
            &current
        ),
        [r#"speaker: "plughw:CARD=MAX98357A,DEV=0" -> "plughw:CARD=USB,DEV=0""#]
    );
}

#[test]
fn every_profile_records_a_complete_fixture() {
    for name in ["pi5-4gb", "pi4-2gb", "pi3bplus-1gb", "zero2w-512mb"] {
        let directory: &Path = &support::profile(name);
        for file in ["model", "cpuinfo", "meminfo", "aplay", "drm", "nmcli"] {
            assert!(directory.join(file).is_file(), "{name}/{file}");
        }
    }
}

fn sandboxes(name: &str) -> (String, String) {
    let board = board(name);
    let facts = detect(&board);
    let plan = plan(&facts, ScreenChoice::Auto);
    (
        audio_sandbox(&plan.speaker.value, &facts.playback, Direction::Playback),
        audio_sandbox(&plan.microphone.value, &facts.capture, Direction::Capture),
    )
}

#[test]
fn sound_device_allowances_follow_the_detected_cards_on_every_board() {
    // Pi 5: MAX98357A amplifier on card 0, the C920's microphone on card 2.
    assert_eq!(
        sandboxes("pi5-4gb"),
        (
            "[Service]\nDeviceAllow=/dev/snd/controlC0 rw\nDeviceAllow=/dev/snd/pcmC0D0p rw\n"
                .into(),
            "[Service]\nDeviceAllow=/dev/snd/controlC2 rw\nDeviceAllow=/dev/snd/pcmC2D0c rw\n"
                .into()
        )
    );
    // Pi 4: the USB speakerphone (card 3) plays and listens.
    assert_eq!(
        sandboxes("pi4-2gb"),
        (
            "[Service]\nDeviceAllow=/dev/snd/controlC3 rw\nDeviceAllow=/dev/snd/pcmC3D0p rw\n"
                .into(),
            "[Service]\nDeviceAllow=/dev/snd/controlC3 rw\nDeviceAllow=/dev/snd/pcmC3D0c rw\n"
                .into()
        )
    );
    // Pi 3 B+: HDMI audio only, and no microphone means no capture device at all.
    assert_eq!(
        sandboxes("pi3bplus-1gb"),
        (
            "[Service]\nDeviceAllow=/dev/snd/controlC0 rw\nDeviceAllow=/dev/snd/pcmC0D0p rw\n"
                .into(),
            "[Service]\n".into()
        )
    );
    // Zero 2 W: the 2-mic HAT on card 1 for both, not the HDMI card 0.
    assert_eq!(
        sandboxes("zero2w-512mb"),
        (
            "[Service]\nDeviceAllow=/dev/snd/controlC1 rw\nDeviceAllow=/dev/snd/pcmC1D0p rw\n"
                .into(),
            "[Service]\nDeviceAllow=/dev/snd/controlC1 rw\nDeviceAllow=/dev/snd/pcmC1D0c rw\n"
                .into()
        )
    );
}

#[test]
fn alsa_names_resolve_to_listed_cards_or_alsa_default() {
    let cards = sound_cards(
        "card 0: MAX98357A [MAX98357A], device 0: i2s [i2s]\ncard 2: C920 [C920], device 0: USB Audio [USB Audio]\ncard 3: Multi [Multi], device 1: Second [Second]\n",
    );
    for (name, expected) in [
        ("plughw:0,0", Some((0, 0))),
        ("hw:2", Some((2, 0))),
        ("plughw:CARD=C920,DEV=0", Some((2, 0))),
        ("hw:CARD=Multi,DEV=1", Some((3, 1))),
        ("sysdefault:CARD=C920", Some((2, 0))),
        // Unknown, unlisted or malformed names fall back to ALSA's default card.
        ("default", Some((0, 0))),
        ("plughw:CARD=Gone,DEV=0", Some((0, 0))),
        ("plughw:CARD=Multi,DEV=0", Some((0, 0))),
        ("plughw:7,0", Some((0, 0))),
        ("plughw:2,x", Some((0, 0))),
        ("plughw:CARD=C920,OTHER=1", Some((2, 0))),
    ] {
        assert_eq!(alsa_device(name, &cards), expected, "{name}");
    }
    assert_eq!(alsa_device("default", &[]), None);
    for (name, expected) in [
        ("plughw:0,0", Some("plughw:CARD=MAX98357A,DEV=0")),
        ("hw:2", Some("hw:CARD=C920,DEV=0")),
        ("plughw:CARD=3,DEV=1", Some("plughw:CARD=Multi,DEV=1")),
        // A number that no longer lists that device has no stable name.
        ("plughw:7,0", None),
        ("plughw:3,0", None),
        // Names by card, defaults and anything else are kept as they are.
        ("plughw:CARD=C920,DEV=0", Some("plughw:CARD=C920,DEV=0")),
        ("default", Some("default")),
        ("plughw:2,x", Some("plughw:2,x")),
        ("plughw:CARD=2,OTHER=1", Some("plughw:CARD=2,OTHER=1")),
    ] {
        assert_eq!(stable_alsa(name, &cards).as_deref(), expected, "{name}");
    }
    assert_eq!(
        audio_sandbox("default", &[], Direction::Playback),
        "[Service]\n"
    );
}
