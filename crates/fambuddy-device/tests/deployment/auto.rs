//! The one-command installer (`install-system --auto`) against the deployment fakes and
//! recorded Raspberry Pi hardware: install or upgrade, hardware-chosen settings, the
//! kiosk screen, and keeping installed settings unless asked to redetect.
use super::{hardware_support as recorded, *};
use fambuddy_device::{
    application::services::deployment::{auto, screen, verification},
    domain::{
        hardware::{AutoOptions, ScreenChoice},
        local_ai,
    },
};

/// The fixture's installation plus an unpacked release bundle and a Pi's hardware.
fn board(f: &Fixture, profile: &str) {
    let repo = &f.options.repo;
    fs::create_dir_all(repo.join("target/release")).unwrap();
    fs::copy(
        &f.options.hub_binary,
        repo.join("target/release/fambuddy-hub"),
    )
    .unwrap();
    fs::copy(
        &f.options.device_binary,
        repo.join("target/release/fambuddy-device"),
    )
    .unwrap();
    fs::create_dir_all(repo.join("target/device-display")).unwrap();
    fs::write(repo.join("target/device-display/index.html"), "screen").unwrap();
    for name in [
        "fambuddy-firewall.service",
        "fambuddy-updater.service",
        "fambuddy-updater.timer",
        "fambuddy-updater.path",
    ] {
        fs::write(repo.join("devices/fambuddy/linux/systemd").join(name), name).unwrap();
    }
    let _ = fs::write(
        f.repository.paths().root.join("media-sandbox.conf"),
        "[Service]\nIPAddressAllow=10.0.0.0/24 224.0.0.251/32\n",
    );
    use_hardware(f, profile);
}
fn use_hardware(f: &Fixture, profile: &str) {
    let system = &f.repository.paths().system;
    let _ = fs::remove_dir_all(system);
    recorded::install_system(profile, system);
    let mut outputs = recorded::outputs(profile, system);
    let home = system.join("home/buddyscreen");
    fs::create_dir_all(&home).unwrap();
    outputs.insert(
        "getent passwd buddyscreen".into(),
        format!("buddyscreen:x:104:104::{}:/bin/bash\n", home.display()).into_bytes(),
    );
    outputs.insert(
        "/usr/bin/tesseract --list-langs".into(),
        b"List of available languages in \"/usr/share/tesseract-ocr/5/tessdata/\" (2):\neng\nosd\n"
            .to_vec(),
    );
    *f.host.recorded.borrow_mut() = outputs;
}
fn fresh(f: &Fixture) {
    fs::remove_dir_all(&f.repository.paths().root).unwrap();
    for directory in ["hub", "agent"] {
        fs::create_dir_all(f.repository.paths().root.join(directory)).unwrap();
    }
    fs::remove_dir_all(&f.repository.paths().application).unwrap();
    fs::create_dir(&f.repository.paths().application).unwrap();
}
fn options(f: &Fixture, screen: ScreenChoice, redetect: bool) -> AutoOptions {
    AutoOptions {
        repo: f.options.repo.clone(),
        provision: ProvisionOptions {
            interface: None,
            address: "10.0.0.2".into(),
            lan: "10.0.0.0/24".into(),
            hostname: "buddy.local".into(),
            app_origin: "https://parent.example".into(),
            media: MediaOptions::default(),
            hardware: None,
            role: None,
        },
        networks: vec![],
        screen,
        redetect,
        listening: None,
    }
}
fn run(f: &Fixture, options: &AutoOptions) -> Result<(String, String)> {
    let mut progress = vec![];
    let summary = auto::run(&f.repository, &f.host, options, &mut progress)?;
    Ok((summary, String::from_utf8(progress).unwrap()))
}
fn written(f: &Fixture, name: &str) -> serde_json::Value {
    let writes = f.repository.writes.borrow();
    let file = writes
        .iter()
        .rev()
        .find(|file| file.path.ends_with(name))
        .unwrap();
    serde_json::from_slice(&file.body).unwrap()
}
fn agent(f: &Fixture) -> serde_json::Value {
    serde_json::from_slice(&fs::read(f.repository.paths().root.join("agent.json")).unwrap())
        .unwrap()
}
fn ran(f: &Fixture, line: &str) -> bool {
    f.host.commands.borrow().iter().any(|c| {
        std::iter::once(c.program.as_str())
            .chain(c.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
            == line
    })
}

#[test]
fn fresh_pi5_install_turns_on_what_the_hardware_supports() {
    let f = fixture();
    board(&f, "pi5-4gb");
    fresh(&f);
    let (summary, progress) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(progress.contains("installing"), "{progress}");
    assert!(progress.contains("Setting up the screen"));
    let settings = written(&f, "agent.json");
    assert_eq!(settings["speaker"], "plughw:CARD=MAX98357A,DEV=0");
    assert_eq!(settings["display_enabled"], true);
    assert_eq!(settings["display_uid"], 104);
    assert_eq!(settings["local_ai"], true);
    // The webcam reads pages: the offline text reader is installed and checked.
    assert_eq!(settings["reading"], true);
    assert!(ran(
        &f,
        "env DEBIAN_FRONTEND=noninteractive apt-get -qq install -y --no-install-recommends tesseract-ocr tesseract-ocr-eng"
    ));
    assert!(ran(&f, "/usr/bin/tesseract --list-langs"));
    assert_eq!(
        settings["hardware"]["model"],
        "Raspberry Pi 5 Model B Rev 1.0"
    );
    let capture = written(&f, "capture.json");
    assert_eq!(capture["microphone"], "plughw:CARD=C920,DEV=0");
    assert_eq!(capture["camera_device"], "/dev/video0");
    let paths = f.repository.paths();
    assert!(
        fs::read_to_string(paths.units.join("fambuddy-capture.service.d/camera.conf"))
            .unwrap()
            .contains("DeviceAllow=/dev/video0 rw")
    );
    // Capture itself is never installed or started.
    assert!(!paths.units.join("fambuddy-capture.service").exists());
    assert!(fs::read_to_string(paths.units.join(screen::LOGIN_DROPIN))
        .unwrap()
        .contains("--autologin buddyscreen"));
    assert!(paths.system.join(screen::WIFI_RULE).is_file());
    assert!(
        fs::read_to_string(paths.system.join("home/buddyscreen/.bash_profile"))
            .unwrap()
            .contains("exec cage")
    );
    let rule = f
        .repository
        .writes
        .borrow()
        .iter()
        .find(|file| file.path.ends_with("50-fambuddy-agent-network.rules"))
        .map(|file| (file.mode, file.owner))
        .unwrap();
    assert_eq!(rule.0, 0o644);
    assert!(ran(
        &f,
        "env DEBIAN_FRONTEND=noninteractive apt-get -qq install -y --no-install-recommends cage chromium fonts-dejavu-core"
    ));
    assert!(!ran(
        &f,
        "useradd --create-home --shell /bin/bash --groups video,render,input buddyscreen"
    ));
    assert!(ran(&f, "usermod -aG fambuddy-ipc buddyscreen"));
    assert!(ran(
        &f,
        "systemctl enable --now fambuddy-updater.timer fambuddy-updater.path"
    ));
    assert!(ran(&f, "systemctl restart getty@tty1.service"));
    // The Buddy comes back after a reboot.
    assert!(ran(
        &f,
        "systemctl enable --now fambuddy-firewall.service fambuddy-hub.service fambuddy-agent.service"
    ));
    for expected in [
        "FamBuddy installed on Raspberry Pi 5 Model B Rev 1.0 (4 GB RAM).",
        "plughw:CARD=MAX98357A,DEV=0 (I2S amplifier/DAC MAX98357A)",
        "/dev/video0",
        "Screen:            on (screen connected on HDMI-A-1)",
        "On-device AI:      off (allowed (4 GB RAM), but this release has no on-device AI server)",
        "Reading:           on (the camera can read a page; needs a FamBuddy license with On-device AI and the camera turned on)",
        "Listening and the camera stay off",
    ] {
        assert!(summary.contains(expected), "{expected}\n{summary}");
    }
}

/// Every `hub.env` this run configured, so an origin cannot slip into any of them.
fn origins(f: &Fixture) -> String {
    f.repository
        .writes
        .borrow()
        .iter()
        .filter(|file| file.path.ends_with("hub.env"))
        .map(|file| String::from_utf8_lossy(&file.body).into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_fresh_install_pairs_with_swavans_app_unless_told_otherwise_and_an_upgrade_keeps_its_own() {
    // An installed FamBuddy upgraded without --app-origin keeps the address it was
    // installed with: the default never replaces a saved setting.
    let installed = fixture();
    board(&installed, "pi4-2gb");
    // The parent app this FamBuddy was installed with, which the upgrade must keep.
    fs::write(
        installed.repository.paths().root.join("hub.env"),
        "FAMBUDDY_DATABASE=existing.db\nFAMBUDDY_APP_ORIGINS=https://parent.example\n",
    )
    .unwrap();
    let mut without = options(&installed, ScreenChoice::Auto, false);
    without.provision.app_origin.clear();
    let (_, progress) = run(&installed, &without).unwrap();
    assert!(!progress.contains("swavan"), "{progress}");
    assert!(
        !origins(&installed).contains("swavan"),
        "{}",
        origins(&installed)
    );

    // The advertised one-command install carries no --app-origin at all.
    let f = fixture();
    board(&f, "pi4-2gb");
    fresh(&f);
    let mut without = options(&f, ScreenChoice::Auto, false);
    without.provision.app_origin.clear();
    let (_, progress) = run(&f, &without).unwrap();
    assert!(
        progress.contains("pairing with https://vulture.swavan.com"),
        "{progress}"
    );
    assert!(
        origins(&f).contains("FAMBUDDY_APP_ORIGINS=https://vulture.swavan.com"),
        "{}",
        origins(&f)
    );
}

#[test]
fn an_incomplete_native_speech_bundle_is_refused_before_anything_is_downloaded_or_run() {
    let f = fixture();
    board(&f, "pi5-4gb");
    with_ai(&f);
    fresh(&f);
    fs::remove_file(f.options.repo.join("target/native/lib/libvosk.so")).unwrap();
    let error = run(&f, &options(&f, ScreenChoice::Auto, false))
        .unwrap_err()
        .to_string();
    assert!(error.contains("target/native/lib/libvosk.so"), "{error}");
    assert!(error.contains("build-native-sdk.sh"), "{error}");
    // Nothing ran and nothing was fetched: no apt, no model, no downtime.
    assert!(f.host.commands.borrow().is_empty());
    assert_eq!(model_downloads(&f), 0);

    // A release carrying no bundle at all is an older one: an upgrade may keep the
    // installed libraries, while a fresh install still insists on them.
    let older = f._temp.path().join("older-release");
    assert!(verification::require_speech_bundle(&f.repository, &older, false).is_ok());
    assert!(verification::require_speech_bundle(&f.repository, &older, true).is_err());
}

#[test]
fn fresh_install_needs_root_and_creates_the_screen_account() {
    let f = fixture();
    board(&f, "pi4-2gb");
    fresh(&f);
    f.host.root.set(false);
    assert!(run(&f, &options(&f, ScreenChoice::Auto, false)).is_err());
    f.host.root.set(true);
    assert!(f.host.commands.borrow().is_empty());
    // --screen on a Pi without a monitor: the screen account is created.
    f.host.viewer.set(false);
    let (summary, _) = run(&f, &options(&f, ScreenChoice::On, false)).unwrap();
    assert!(ran(
        &f,
        "useradd --create-home --shell /bin/bash --groups video,render,input buddyscreen"
    ));
    assert!(ran(&f, "passwd --lock buddyscreen"));
    let settings = written(&f, "agent.json");
    assert_eq!(settings["speaker"], "plughw:CARD=USB,DEV=0");
    assert_eq!(settings["display_enabled"], true);
    assert_eq!(settings["local_ai"], false);
    assert!(written(&f, "capture.json").get("camera_device").is_none());
    assert!(summary.contains("turned on with --screen"), "{summary}");
    assert!(summary.contains("imx708"), "{summary}");
}

#[test]
fn upgrades_keep_settings_report_changed_hardware_and_redetect_on_request() {
    let f = fixture();
    board(&f, "pi4-2gb");
    let (summary, progress) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(progress.contains("upgrading"), "{progress}");
    assert!(summary.contains("FamBuddy upgraded"), "{summary}");
    // Installations from before boot start was enabled come back after a reboot too.
    assert!(ran(
        &f,
        "systemctl enable fambuddy-firewall.service fambuddy-hub.service fambuddy-agent.service"
    ));
    let installed = agent(&f);
    // A setting the installation lacked is added; everything else is kept.
    assert_eq!(installed["speaker"], "plughw:CARD=USB,DEV=0");
    assert_eq!(installed["voice_feedback"], false);
    assert_eq!(installed["display_enabled"], false);
    assert_eq!(installed["local_ai"], false);
    assert_eq!(installed["hardware"]["memory_mib"], 2048);
    assert!(!f.repository.paths().root.join("capture.json").exists());

    // New board, same settings until --redetect.
    use_hardware(&f, "pi5-4gb");
    fs::write(
        f.repository.paths().root.join("capture.json"),
        r#"{"microphone":"plughw:2,0","socket":"/run/fambuddy/capture.sock"}"#,
    )
    .unwrap();
    let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    let kept = agent(&f);
    assert_eq!(kept["speaker"], "plughw:CARD=USB,DEV=0");
    assert_eq!(kept["display_enabled"], false);
    assert_eq!(kept["hardware"]["memory_mib"], 2048);
    for expected in [
        "Hardware changed since these settings were chosen",
        "--redetect",
        "kept; detected plughw:CARD=MAX98357A,DEV=0",
        "Screen:            off (kept; detected on",
        "capture settings kept",
    ] {
        assert!(summary.contains(expected), "{expected}\n{summary}");
    }
    assert!(!ran(&f, "systemctl restart getty@tty1.service"));

    let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, true)).unwrap();
    let redetected = agent(&f);
    assert_eq!(redetected["speaker"], "plughw:CARD=MAX98357A,DEV=0");
    assert_eq!(redetected["display_enabled"], true);
    assert_eq!(redetected["display_uid"], 104);
    assert_eq!(redetected["local_ai"], true);
    assert_eq!(redetected["hardware"]["memory_mib"], 4096);
    assert_eq!(redetected["voice_feedback"], false);
    let capture: serde_json::Value =
        serde_json::from_slice(&fs::read(f.repository.paths().root.join("capture.json")).unwrap())
            .unwrap();
    assert_eq!(capture["microphone"], "plughw:CARD=C920,DEV=0");
    assert_eq!(capture["camera_device"], "/dev/video0");
    assert_eq!(capture["socket"], "/run/fambuddy/capture.sock");
    assert!(!summary.contains("Hardware changed"), "{summary}");
    assert!(ran(&f, "systemctl restart getty@tty1.service"));
    let login = f.repository.paths().units.join(screen::LOGIN_DROPIN);
    assert!(login.is_file());

    // The installed models are reused instead of downloaded again.
    let downloads = f
        .host
        .commands
        .borrow()
        .iter()
        .filter(|c| c.program == "curl" && c.args.iter().any(|a| a.contains("huggingface")))
        .count();
    // An upgrade that keeps the screen restarts it on the new viewer and screen app.
    f.host.commands.borrow_mut().clear();
    run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(ran(&f, "systemctl restart getty@tty1.service"));
    f.host.commands.borrow_mut().clear();
    let (summary, _) = run(&f, &options(&f, ScreenChoice::Off, false)).unwrap();
    assert!(downloads > 0);
    assert!(!f
        .host
        .commands
        .borrow()
        .iter()
        .any(|c| c.program == "curl" && c.args.iter().any(|a| a.contains("huggingface"))));
    let off = agent(&f);
    assert_eq!(off["display_enabled"], false);
    assert!(off.get("display_uid").is_none());
    assert_eq!(off["speaker"], "plughw:CARD=MAX98357A,DEV=0");
    assert!(!login.exists());
    assert!(!f.repository.paths().system.join(screen::WIFI_RULE).exists());
    assert!(summary.contains("turned off with --no-screen"), "{summary}");
}

#[test]
fn an_upgrade_stops_running_capture_itself_and_needs_no_parent_mute() {
    let f = fixture();
    board(&f, "pi3bplus-1gb");
    f.host.muted.set(false);
    f.host.capture_active.set(true);
    let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(summary.contains("FamBuddy upgraded"), "{summary}");
    assert!(ran(
        &f,
        "systemctl start fambuddy-firewall.service fambuddy-hub.service fambuddy-agent.service"
    ));
    assert!(ran(
        &f,
        "systemctl stop fambuddy-capture.service fambuddy-indicator.service"
    ));
    assert!(ran(&f, "systemctl start fambuddy-indicator.service"));
    assert!(ran(&f, "systemctl start fambuddy-capture.service"));
    assert!(f.host.capture_active.get());
}

#[test]
fn an_upgrade_needs_the_installed_buddy_to_answer_before_anything_changes() {
    let f = fixture();
    board(&f, "pi3bplus-1gb");
    f.host.unauthenticated.set(true);
    let error = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap_err();
    assert!(error.to_string().contains("authenticate"), "{error}");
    assert!(!f
        .host
        .commands
        .borrow()
        .iter()
        .any(|c| c.program == "curl" || c.program == "env"));
}

#[test]
fn the_screen_command_turns_the_kiosk_on_and_off_on_an_installed_buddy() {
    let f = fixture();
    board(&f, "zero2w-512mb");
    let application = &f.repository.paths().application;
    fs::write(application.join("bin/fambuddy-device"), "device").unwrap();
    assert!(screen::set(&f.repository, &f.host, true)
        .unwrap_err()
        .to_string()
        .contains("no screen files"));
    fs::create_dir_all(application.join("display")).unwrap();
    fs::write(application.join("display/index.html"), "screen").unwrap();
    let message = screen::set(&f.repository, &f.host, true).unwrap();
    assert!(message.contains("uid 104"), "{message}");
    assert!(message.contains("Wi-Fi from the screen on"), "{message}");
    let on = agent(&f);
    assert_eq!(on["display_enabled"], true);
    assert_eq!(on["display_uid"], 104);
    assert_eq!(on["voice_feedback"], false);
    assert!(ran(&f, "systemctl restart fambuddy-agent.service"));
    let message = screen::set(&f.repository, &f.host, false).unwrap();
    assert_eq!(message, "Buddy screen off.");
    assert_eq!(agent(&f)["display_enabled"], false);
    assert!(!f
        .repository
        .paths()
        .units
        .join(screen::LOGIN_DROPIN)
        .exists());
    f.host.root.set(false);
    assert!(screen::set(&f.repository, &f.host, true).is_err());
    f.host.root.set(true);
    fs::remove_file(application.join("bin/fambuddy-device")).unwrap();
    assert!(screen::set(&f.repository, &f.host, false).is_err());
    // Without NetworkManager the kiosk comes up without the Wi-Fi rule.
    f.host.recorded.borrow_mut().insert(
        "nmcli --terse --fields TYPE,STATE device".into(),
        b"".to_vec(),
    );
    let uid = screen::prepare(&f.repository, &f.host, false).unwrap();
    assert_eq!(uid, 104);
    assert!(!f.repository.paths().system.join(screen::WIFI_RULE).exists());
    f.host
        .recorded
        .borrow_mut()
        .remove("getent passwd buddyscreen");
    assert!(screen::prepare(&f.repository, &f.host, false).is_err());
    screen::remove(&f.repository, &f.host).unwrap();
}

#[test]
fn screen_setup_stops_at_the_first_failing_step() {
    let f = fixture();
    board(&f, "pi5-4gb");
    let application = &f.repository.paths().application;
    fs::write(application.join("bin/fambuddy-device"), "device").unwrap();
    fs::create_dir_all(application.join("display")).unwrap();
    fs::write(application.join("display/index.html"), "screen").unwrap();
    f.host.viewer.set(false);
    for (program, argument) in [
        ("env", "DEBIAN_FRONTEND=noninteractive"),
        ("id", "-u"),
        ("useradd", "--create-home"),
        ("passwd", "--lock"),
        ("usermod", "-aG"),
        ("getent", "passwd"),
        ("systemctl", "restart"),
        ("systemctl", "daemon-reload"),
    ] {
        *f.host.fail.borrow_mut() = Some((program.into(), argument.into()));
        assert!(
            screen::set(&f.repository, &f.host, true).is_err(),
            "{program} {argument}"
        );
    }
    // Without NetworkManager the screen comes up without Wi-Fi changes.
    f.host.available.set(false);
    let message = screen::set(&f.repository, &f.host, true).unwrap();
    assert!(
        message.contains("NetworkManager does not manage Wi-Fi"),
        "{message}"
    );
    *f.host.fail.borrow_mut() = Some(("systemctl".into(), "restart".into()));
    assert!(screen::set(&f.repository, &f.host, false).is_err());
}

#[test]
fn a_failed_upgrade_also_undoes_a_screen_set_up_for_it() {
    let f = fixture();
    board(&f, "pi5-4gb");
    *f.host.fail.borrow_mut() = Some(("nft".into(), "--check".into()));
    assert!(run(&f, &options(&f, ScreenChoice::Auto, true)).is_err());
    let paths = f.repository.paths();
    assert!(ran(&f, "usermod -aG fambuddy-ipc buddyscreen"));
    assert!(!paths.units.join(screen::LOGIN_DROPIN).exists());
    assert!(!paths.system.join(screen::WIFI_RULE).exists());
    assert_eq!(agent(&f)["display_enabled"], false);
    assert!(!ran(&f, "systemctl restart getty@tty1.service"));
}

#[test]
fn the_agent_and_capture_may_open_only_the_detected_sound_cards() {
    use fambuddy_device::application::services::deployment::hardware::{
        AGENT_AUDIO, CAPTURE_AUDIO,
    };
    let f = fixture();
    board(&f, "pi5-4gb");
    fresh(&f);
    run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    let units = f.repository.paths().units.clone();
    let read = |name: &str| fs::read_to_string(units.join(name)).unwrap();
    assert_eq!(
        read(AGENT_AUDIO),
        "[Service]\nDeviceAllow=/dev/snd/controlC0 rw\nDeviceAllow=/dev/snd/pcmC0D0p rw\n"
    );
    assert_eq!(
        read(CAPTURE_AUDIO),
        "[Service]\nDeviceAllow=/dev/snd/controlC2 rw\nDeviceAllow=/dev/snd/pcmC2D0c rw\n"
    );

    // An upgrade (including the signed updater's) rewrites them from the configured
    // devices and today's card numbers.
    let f = fixture();
    board(&f, "pi4-2gb");
    fs::write(
        f.repository.paths().root.join("capture.json"),
        r#"{"microphone":"plughw:CARD=USB,DEV=0"}"#,
    )
    .unwrap();
    run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    let units = f.repository.paths().units.clone();
    let read = |name: &str| fs::read_to_string(units.join(name)).unwrap();
    assert!(read(AGENT_AUDIO).contains("pcmC3D0p"));
    assert!(read(CAPTURE_AUDIO).contains("pcmC3D0c"));
    // The microphone moved to the C920 and the speaker to the amplifier: --redetect.
    use_hardware(&f, "pi5-4gb");
    run(&f, &options(&f, ScreenChoice::Auto, true)).unwrap();
    assert!(read(AGENT_AUDIO).contains("pcmC0D0p"));
    assert!(read(CAPTURE_AUDIO).contains("pcmC2D0c"));
    assert!(!read(CAPTURE_AUDIO).contains("C3"));
}

/// The release carries the llama.cpp server builds and the on-device AI unit.
fn with_ai(f: &Fixture) {
    let repo = &f.options.repo;
    for server in [local_ai::SERVER, local_ai::SERVER_DOT_PRODUCT] {
        let path = repo.join("target/native").join(server);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "llama-server").unwrap();
    }
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(local_ai::UNIT_SOURCE),
        repo.join(local_ai::UNIT_SOURCE),
    )
    .unwrap();
}
fn model(f: &Fixture) -> PathBuf {
    f.repository
        .paths()
        .system
        .join(local_ai::MODEL_DIRECTORY)
        .join(local_ai::MODEL_FILE)
}
fn model_downloads(f: &Fixture) -> usize {
    f.host
        .commands
        .borrow()
        .iter()
        .filter(|c| {
            c.program == "curl" && c.args.last().is_some_and(|url| url == local_ai::MODEL_URL)
        })
        .count()
}

#[test]
fn a_4gb_pi_gets_the_on_device_ai_service_with_a_verified_model() {
    let f = fixture();
    board(&f, "pi5-4gb");
    with_ai(&f);
    fresh(&f);
    let (summary, progress) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(progress.contains("on-device AI model"), "{progress}");
    assert_eq!(model_downloads(&f), 1);
    assert_eq!(fs::read(model(&f)).unwrap(), b"verified-fixture");
    let paths = f.repository.paths();
    // The unit, the hub's address of the server and the Pi 5's dot-product build.
    assert!(paths.units.join(local_ai::UNIT).is_file());
    assert_eq!(
        fs::read_to_string(paths.units.join(local_ai::HUB_DROPIN)).unwrap(),
        "[Service]\nEnvironment=FAMBUDDY_LOCAL_AI=http://127.0.0.1:8095\n"
    );
    let server = fs::read_to_string(paths.units.join(local_ai::SERVER_DROPIN)).unwrap();
    assert!(server.contains("ExecStart=\nExecStart=/opt/fambuddy/libexec/llama-server-dotprod --model /var/lib/fambuddy-ai/models/qwen2.5-1.5b-instruct-q4_k_m.gguf --host 127.0.0.1 --port 8095"), "{server}");
    // The release's server builds are installed with the application.
    assert!(paths
        .application
        .join(local_ai::SERVER_DOT_PRODUCT)
        .is_file());
    assert!(ran(&f, "systemctl enable --now fambuddy-ai.service"));
    assert!(
        summary.contains("On-device AI:      on (4 GB RAM; Armv8.2 build"),
        "{summary}"
    );
}

#[test]
fn smaller_pis_never_download_the_model_or_run_the_service() {
    for profile in ["pi4-2gb", "pi3bplus-1gb", "zero2w-512mb"] {
        let f = fixture();
        board(&f, profile);
        with_ai(&f);
        fresh(&f);
        let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
        assert_eq!(model_downloads(&f), 0, "{profile}");
        assert!(!model(&f).exists(), "{profile}");
        let paths = f.repository.paths();
        assert!(!paths.units.join(local_ai::UNIT).exists(), "{profile}");
        assert!(
            !paths.units.join(local_ai::HUB_DROPIN).exists(),
            "{profile}"
        );
        assert!(
            !f.host
                .commands
                .borrow()
                .iter()
                .any(|c| c.args.iter().any(|a| a == local_ai::UNIT)),
            "{profile}"
        );
        assert!(
            summary.contains("On-device AI:      off (needs 4 GB RAM"),
            "{summary}"
        );
    }
}

#[test]
fn a_model_that_does_not_verify_is_never_kept_and_the_install_goes_on_without_ai() {
    let f = fixture();
    board(&f, "pi5-4gb");
    with_ai(&f);
    fresh(&f);
    f.host
        .downloads
        .borrow_mut()
        .insert(local_ai::MODEL_URL.into(), b"tampered".to_vec());
    let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(!model(&f).exists());
    assert!(fs::read_dir(model(&f).parent().unwrap())
        .unwrap()
        .next()
        .is_none());
    assert!(!f.repository.paths().units.join(local_ai::UNIT).exists());
    assert!(!ran(&f, "systemctl enable --now fambuddy-ai.service"));
    assert!(
        summary.contains("could not be downloaded and verified"),
        "{summary}"
    );
}

#[test]
fn redetect_turns_on_device_ai_on_and_off_with_the_hardware() {
    let f = fixture();
    board(&f, "pi4-2gb");
    with_ai(&f);
    run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(!f.repository.paths().units.join(local_ai::UNIT).exists());
    // Moved to a Pi 5 (4 GB): on with --redetect only.
    use_hardware(&f, "pi5-4gb");
    run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert_eq!(model_downloads(&f), 0);
    run(&f, &options(&f, ScreenChoice::Auto, true)).unwrap();
    assert_eq!(model_downloads(&f), 1);
    let paths = f.repository.paths().clone();
    assert!(paths.units.join(local_ai::UNIT).is_file());
    assert!(ran(&f, "systemctl enable --now fambuddy-ai.service"));
    // An upgrade keeps it and reuses the verified model.
    f.host.commands.borrow_mut().clear();
    run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert_eq!(model_downloads(&f), 0);
    assert!(ran(&f, "systemctl enable --now fambuddy-ai.service"));
    // Back to a 2 GB Pi: off, and the hub no longer asks it.
    use_hardware(&f, "pi4-2gb");
    run(&f, &options(&f, ScreenChoice::Auto, true)).unwrap();
    assert!(ran(&f, "systemctl disable --now fambuddy-ai.service"));
    assert_eq!(
        fs::read_to_string(paths.units.join(local_ai::HUB_DROPIN)).unwrap(),
        "[Service]\n"
    );
    assert_eq!(agent(&f)["local_ai"], false);
}

#[test]
fn the_text_reader_is_installed_only_with_a_camera_and_only_on_when_it_checks_out() {
    // No USB camera: nothing to read with, no packages.
    let f = fixture();
    board(&f, "pi4-2gb");
    fresh(&f);
    let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(!f.host.commands.borrow().iter().any(|command| command
        .args
        .iter()
        .any(|arg| arg.starts_with("tesseract"))
        || command.program.contains("tesseract")));
    assert_eq!(written(&f, "agent.json")["reading"], false);
    assert!(
        summary.contains("Reading:           off (needs a camera)"),
        "{summary}"
    );
    // A camera, but the reader has no English data: reading stays off, the install goes on.
    let f = fixture();
    board(&f, "pi5-4gb");
    fresh(&f);
    f.host
        .recorded
        .borrow_mut()
        .insert("/usr/bin/tesseract --list-langs".into(), b"osd\n".to_vec());
    let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert_eq!(written(&f, "agent.json")["reading"], false);
    assert!(
        summary.contains("Reading:           off (the offline text reader could not be installed or checked; run the installer again)"),
        "{summary}"
    );
}

fn listening_units(f: &Fixture) {
    for path in [
        "devices/fambuddy/linux/systemd/fambuddy-capture.service",
        "devices/fambuddy/raspberry-pi/fambuddy-indicator.service",
    ] {
        let path = f.options.repo.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "unit").unwrap();
    }
}
fn position(f: &Fixture, line: &str) -> usize {
    f.host
        .commands
        .borrow()
        .iter()
        .position(|c| {
            std::iter::once(c.program.as_str())
                .chain(c.args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ")
                == line
        })
        .unwrap()
}

#[test]
fn enable_listening_turns_the_microphone_service_on_and_disable_listening_turns_it_off() {
    let f = fixture();
    board(&f, "pi5-4gb");
    listening_units(&f);
    fs::write(
        f.repository.paths().root.join("capture.json"),
        r#"{"microphone":"plughw:2,0","socket":"/run/fambuddy/capture.sock"}"#,
    )
    .unwrap();
    let mut options = options(&f, ScreenChoice::Auto, true);
    options.listening = Some(true);
    let (summary, _) = run(&f, &options).unwrap();
    assert!(summary.contains("Listening:         on"), "{summary}");
    for unit in ["fambuddy-capture.service", "fambuddy-indicator.service"] {
        assert!(f.repository.paths().units.join(unit).is_file());
    }
    assert!(ran(
        &f,
        "systemctl enable fambuddy-indicator.service fambuddy-capture.service"
    ));
    // The light is on before the microphone.
    assert!(
        position(&f, "systemctl start fambuddy-indicator.service")
            < position(&f, "systemctl start fambuddy-capture.service")
    );

    f.host.commands.borrow_mut().clear();
    options.redetect = false;
    options.listening = Some(false);
    let (summary, _) = run(&f, &options).unwrap();
    assert!(summary.contains("Listening:         off"), "{summary}");
    assert!(ran(
        &f,
        "systemctl disable --now fambuddy-capture.service fambuddy-indicator.service"
    ));

    // Without either flag nothing about listening changes.
    f.host.commands.borrow_mut().clear();
    options.listening = None;
    let (summary, _) = run(&f, &options).unwrap();
    assert!(summary.contains("--enable-listening"), "{summary}");
    assert!(!f
        .host
        .commands
        .borrow()
        .iter()
        .any(|c| c.program == "systemctl"
            && matches!(
                c.args.first().map(String::as_str),
                Some("enable" | "disable")
            )
            && c.args.iter().any(|a| a.contains("capture"))));
}

#[test]
fn enable_listening_needs_a_microphone() {
    let f = fixture();
    board(&f, "pi4-2gb");
    listening_units(&f);
    let mut options = options(&f, ScreenChoice::Auto, false);
    options.listening = Some(true);
    let error = run(&f, &options).unwrap_err();
    assert!(error.to_string().contains("No microphone"), "{error}");
    assert!(!ran(
        &f,
        "systemctl enable fambuddy-indicator.service fambuddy-capture.service"
    ));
}

#[test]
fn an_upgrade_names_kept_sound_devices_by_card_so_renumbering_cannot_move_them() {
    let f = fixture();
    board(&f, "pi5-4gb");
    let root = f.repository.paths().root.clone();
    let mut agent = agent(&f);
    agent["speaker"] = "plughw:0,0".into();
    fs::write(root.join("agent.json"), agent.to_string()).unwrap();
    // Card 3 is HDMI now, with nothing to record from: the microphone it named is gone.
    fs::write(
        root.join("capture.json"),
        r#"{"microphone":"plughw:3,0","socket":"/run/fambuddy/capture.sock"}"#,
    )
    .unwrap();
    let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert_eq!(agent_speaker(&f), "plughw:CARD=MAX98357A,DEV=0");
    let capture: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("capture.json")).unwrap()).unwrap();
    assert_eq!(capture["microphone"], "plughw:CARD=C920,DEV=0");
    for expected in [
        "speaker plughw:0,0 is now plughw:CARD=MAX98357A,DEV=0",
        "microphone plughw:3,0 is now plughw:CARD=C920,DEV=0",
    ] {
        assert!(summary.contains(expected), "{expected}\n{summary}");
    }
    let allowed = fs::read_to_string(
        f.repository
            .paths()
            .units
            .join("fambuddy-capture.service.d/audio.conf"),
    )
    .unwrap();
    assert!(allowed.contains("/dev/snd/pcmC2D0c"), "{allowed}");

    // Names by card stay as they are.
    let (summary, _) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(!summary.contains("is now"), "{summary}");
}
fn agent_speaker(f: &Fixture) -> String {
    agent(f)["speaker"].as_str().unwrap().to_owned()
}

/// The agent's media sandbox drop-in as installed: its `IPAddressAllow` is the trusted LAN.
fn media_dropin(f: &Fixture) -> String {
    fs::read_to_string(
        f.repository
            .paths()
            .units
            .join("fambuddy-agent.service.d/media.conf"),
    )
    .unwrap()
}

#[test]
fn an_upgrade_on_a_new_home_network_also_trusts_it_and_says_so() {
    let f = fixture();
    board(&f, "pi3bplus-1gb");
    // Installed on 10.0.0.0/24; the Buddy is now on Wi-Fi at 192.168.20.237.
    network_host(&f, json!([lan_interface("wlan0", "192.168.20.237")]));
    let (summary, progress) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(summary.contains("FamBuddy upgraded"), "{summary}");
    assert!(
        progress.contains("FamBuddy is now on home network 192.168.20.0/24; allowing it too."),
        "{progress}"
    );
    let sandbox = media_dropin(&f);
    assert!(
        sandbox.contains("10.0.0.0/24") && sandbox.contains("192.168.20.0/24"),
        "{sandbox}"
    );
}

#[test]
fn an_upgrade_keeps_the_installed_network_when_it_is_still_home_or_unclear() {
    for interfaces in [
        // Still on the installed network: nothing to add.
        json!([lan_interface("wlan0", "10.0.0.7")]),
        // Two networks at once: someone must choose with --lan, so nothing is added.
        json!([
            lan_interface("eth0", "192.168.5.2"),
            lan_interface("wlan0", "192.168.20.2")
        ]),
    ] {
        let f = fixture();
        board(&f, "pi3bplus-1gb");
        network_host(&f, interfaces);
        let (_, progress) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
        assert!(!progress.contains("now on home network"), "{progress}");
        let sandbox = media_dropin(&f);
        assert!(sandbox.contains("10.0.0.0/24"), "{sandbox}");
        assert!(!sandbox.contains("192.168."), "{sandbox}");
    }
    // An explicit --lan is used exactly, with no detection.
    let f = fixture();
    board(&f, "pi3bplus-1gb");
    network_host(&f, json!([lan_interface("wlan0", "192.168.20.237")]));
    let mut chosen = options(&f, ScreenChoice::Auto, false);
    chosen.networks = vec!["172.16.4.0/24".into()];
    let (_, progress) = run(&f, &chosen).unwrap();
    assert!(!progress.contains("now on home network"), "{progress}");
    let sandbox = media_dropin(&f);
    assert!(
        sandbox.contains("172.16.4.0/24") && !sandbox.contains("192.168.20"),
        "{sandbox}"
    );
}

#[path = "sibling.rs"]
mod sibling;
