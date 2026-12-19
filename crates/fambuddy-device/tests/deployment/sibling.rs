//! A Sibling (`install-system --role sibling`): a headless Buddy with only the firewall,
//! the hub and the on-device AI, installed and upgraded against the deployment fakes.
use super::*;
use fambuddy_device::{application::services::deployment::provision, domain::deployment::Role};

/// A fresh device with the release, its on-device AI server and a Pi's hardware; the
/// fixture's old agent unit is gone, as on a device that never had FamBuddy.
fn device(f: &Fixture, profile: &str) {
    board(f, profile);
    with_ai(f);
    fresh(f);
    fs::remove_file(f.repository.paths().units.join("fambuddy-agent.service")).unwrap();
    fs::remove_file(f.repository.paths().units.join("fambuddy-hub.service")).unwrap();
}
fn sibling(f: &Fixture) -> AutoOptions {
    let mut options = options(f, ScreenChoice::Auto, false);
    options.provision.role = Some(Role::Sibling);
    options
}
/// The fake repository writes only files the test user owns; an upgrade needs the
/// service accounts' files a real install leaves.
fn as_installed(f: &Fixture) {
    for file in f.repository.writes.borrow().iter() {
        if !file.path.exists() {
            fs::write(&file.path, &file.body).unwrap();
        }
    }
}
fn hub_env(f: &Fixture) -> String {
    fs::read_to_string(f.repository.paths().root.join("hub.env")).unwrap()
}
/// No unit or drop-in that gives a Sibling an agent, capture, a screen, sound, a camera
/// or the updater, and none of them was started.
fn assert_headless(f: &Fixture) {
    let paths = f.repository.paths();
    for unit in [
        "fambuddy-agent.service",
        "fambuddy-capture.service",
        "fambuddy-indicator.service",
        "fambuddy-updater.service",
        "fambuddy-updater.timer",
        "fambuddy-updater.path",
        "fambuddy-agent.service.d/media.conf",
        "fambuddy-agent.service.d/audio.conf",
        "fambuddy-capture.service.d/audio.conf",
        "fambuddy-capture.service.d/camera.conf",
        screen::LOGIN_DROPIN,
    ] {
        assert!(!paths.units.join(unit).exists(), "{unit}");
    }
    assert!(!paths.root.join("capture.json").exists());
    assert!(!paths.system.join(screen::WIFI_RULE).exists());
    for command in f.host.commands.borrow().iter() {
        let line = std::iter::once(command.program.as_str())
            .chain(command.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        if command.program == "systemctl" && command.args[0] != "is-active" {
            for unit in ["agent", "capture", "indicator", "updater", "getty"] {
                assert!(!line.contains(unit), "{line}");
            }
        }
        assert!(!line.contains("cage chromium"), "{line}");
        assert!(!line.contains("tesseract"), "{line}");
    }
}

#[test]
fn a_sibling_installs_only_the_hub_and_on_device_ai_and_says_it_is_headless() {
    let f = fixture();
    device(&f, "pi5-4gb");
    let (summary, _) = run(&f, &sibling(&f)).unwrap();
    let paths = f.repository.paths();
    for unit in [
        "fambuddy-firewall.service",
        "fambuddy-hub.service",
        "fambuddy-hub.service.d/provider-hosts.conf",
        local_ai::UNIT,
        local_ai::HUB_DROPIN,
        local_ai::SERVER_DROPIN,
    ] {
        assert!(paths.units.join(unit).is_file(), "{unit}");
    }
    assert!(ran(
        &f,
        "systemctl enable --now fambuddy-firewall.service fambuddy-hub.service fambuddy-ai.service"
    ));
    assert!(ran(&f, "systemctl is-active fambuddy-hub.service"));
    assert_headless(&f);
    // The hub knows it is a Sibling, and its firewall is the Buddy hub's.
    assert!(hub_env(&f).lines().any(|l| l == "FAMBUDDY_ROLE=sibling"));
    let rules = fs::read_to_string(paths.root.join("firewall.nft")).unwrap();
    let buddy = fixture();
    board(&buddy, "pi5-4gb");
    with_ai(&buddy);
    fresh(&buddy);
    run(&buddy, &options(&buddy, ScreenChoice::Auto, false)).unwrap();
    assert_eq!(
        rules,
        fs::read_to_string(buddy.repository.paths().root.join("firewall.nft")).unwrap()
    );
    for expected in [
        "FamBuddy Sibling installed on Raspberry Pi 5 Model B Rev 1.0 (4 GB RAM).",
        "On-device AI:      on (Armv8.2 build",
        "no microphone, speaker, camera or screen",
        "running the installer again",
    ] {
        assert!(summary.contains(expected), "{expected}\n{summary}");
    }
}

#[test]
fn a_buddy_install_writes_no_role() {
    let f = fixture();
    board(&f, "pi5-4gb");
    fresh(&f);
    let mut options = options(&f, ScreenChoice::Auto, false);
    options.provision.role = Some(Role::Buddy);
    run(&f, &options).unwrap();
    assert!(!hub_env(&f).contains("FAMBUDDY_ROLE"));
    assert!(f
        .repository
        .paths()
        .units
        .join("fambuddy-agent.service")
        .is_file());
}

#[test]
fn a_sibling_is_refused_without_on_device_ai_before_anything_is_installed() {
    // Too little memory.
    let f = fixture();
    device(&f, "pi4-2gb");
    let error = run(&f, &sibling(&f)).unwrap_err().to_string();
    assert_eq!(
        error,
        "A Sibling needs on-device AI: a 64-bit device with at least 4 GB of memory; this one has 2 GB."
    );
    assert!(!f.repository.paths().root.join("hub.env").exists());
    assert_eq!(model_downloads(&f), 0);
    // A release without the server.
    let f = fixture();
    board(&f, "pi5-4gb");
    fresh(&f);
    let error = run(&f, &sibling(&f)).unwrap_err().to_string();
    assert!(error.contains("no on-device AI server"), "{error}");
    assert!(!f.repository.paths().root.join("hub.env").exists());
    // A model that does not verify.
    let f = fixture();
    device(&f, "pi5-4gb");
    f.host
        .downloads
        .borrow_mut()
        .insert(local_ai::MODEL_URL.into(), b"tampered".to_vec());
    let error = run(&f, &sibling(&f)).unwrap_err().to_string();
    assert!(
        error.contains("could not be downloaded and verified"),
        "{error}"
    );
    assert!(!f.repository.paths().root.join("hub.env").exists());
}

#[test]
fn a_sibling_refuses_a_screen_or_listening() {
    let f = fixture();
    device(&f, "pi5-4gb");
    let mut options = sibling(&f);
    options.screen = ScreenChoice::On;
    assert!(run(&f, &options).is_err());
    let mut options = sibling(&f);
    options.listening = Some(true);
    assert!(run(&f, &options).is_err());
    assert!(!f.repository.paths().root.join("hub.env").exists());
}

#[test]
fn the_manual_installer_sets_up_a_sibling_too() {
    let f = fixture();
    device(&f, "pi5-4gb");
    let repo = &f.options.repo;
    fs::create_dir_all(repo.join("models/voice")).unwrap();
    for (name, _) in VOICE_ARTIFACTS {
        fs::copy(
            f.options.models.join(name),
            repo.join("models/voice").join(name),
        )
        .unwrap();
    }
    let mut install = options(&f, ScreenChoice::Auto, false).provision;
    install.role = Some(Role::Sibling);
    let message = provision::install_system(&f.repository, &f.host, repo, &install).unwrap();
    assert!(
        message.contains("no microphone, speaker, camera or screen"),
        "{message}"
    );
    assert_eq!(model_downloads(&f), 1);
    assert!(f.repository.paths().units.join(local_ai::UNIT).is_file());
    assert!(hub_env(&f).lines().any(|l| l == "FAMBUDDY_ROLE=sibling"));
    assert_headless(&f);
    // Without enough memory it is refused before anything is installed.
    let f = fixture();
    device(&f, "pi4-2gb");
    let mut install = options(&f, ScreenChoice::Auto, false).provision;
    install.role = Some(Role::Sibling);
    let error = provision::install_system(&f.repository, &f.host, &f.options.repo, &install)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("A Sibling needs on-device AI"), "{error}");
    assert!(!f.repository.paths().root.join("hub.env").exists());
}

#[test]
fn a_sibling_upgrade_keeps_its_role_and_never_adds_the_agent() {
    let f = fixture();
    device(&f, "pi5-4gb");
    run(&f, &sibling(&f)).unwrap();
    as_installed(&f);
    f.host.commands.borrow_mut().clear();
    // Upgrading: the role comes from hub.env, not from the command line.
    let (summary, progress) = run(&f, &options(&f, ScreenChoice::Auto, false)).unwrap();
    assert!(progress.contains("upgrading"), "{progress}");
    assert!(summary.contains("FamBuddy Sibling upgraded"), "{summary}");
    assert!(hub_env(&f).lines().any(|l| l == "FAMBUDDY_ROLE=sibling"));
    assert!(ran(
        &f,
        "systemctl start fambuddy-firewall.service fambuddy-hub.service"
    ));
    assert!(ran(&f, "systemctl stop fambuddy-hub.service"));
    assert!(ran(&f, "systemctl start fambuddy-hub.service"));
    assert!(ran(
        &f,
        "systemctl enable fambuddy-firewall.service fambuddy-hub.service"
    ));
    assert!(ran(&f, "systemctl enable --now fambuddy-ai.service"));
    // A Sibling has no agent to authenticate or mute.
    assert!(!f
        .host
        .commands
        .borrow()
        .iter()
        .any(|c| c.args.iter().any(|a| a == "gateway-status")));
    assert_headless(&f);
    // The reviewed manual upgrade keeps it too, without a parent's mute.
    f.host.muted.set(false);
    let mut manual = f.options.clone();
    manual.role = Some(Role::Sibling);
    upgrade::upgrade(&f.repository, &f.host, &manual).unwrap();
    assert!(hub_env(&f).lines().any(|l| l == "FAMBUDDY_ROLE=sibling"));
    assert_headless(&f);
    // Verifying the installation needs no mute either.
    assert!(verification::verify_installation(&f.repository, &f.host)
        .unwrap()
        .contains("Sibling"));
}

#[test]
fn changing_the_role_on_upgrade_needs_a_fresh_install() {
    // A Buddy cannot become a Sibling.
    let f = fixture();
    board(&f, "pi5-4gb");
    with_ai(&f);
    let error = run(&f, &sibling(&f)).unwrap_err().to_string();
    assert!(
        error.starts_with("Changing the role needs a fresh install"),
        "{error}"
    );
    let mut manual = f.options.clone();
    manual.role = Some(Role::Sibling);
    let error = upgrade::upgrade(&f.repository, &f.host, &manual)
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("Changing the role needs a fresh install"),
        "{error}"
    );
    assert!(f
        .host
        .commands
        .borrow()
        .iter()
        .all(|c| c.args.first().map(String::as_str) != Some("stop")));
    // Nor a Sibling a Buddy.
    let f = fixture();
    device(&f, "pi5-4gb");
    run(&f, &sibling(&f)).unwrap();
    as_installed(&f);
    let mut buddy = options(&f, ScreenChoice::Auto, false);
    buddy.provision.role = Some(Role::Buddy);
    let error = run(&f, &buddy).unwrap_err().to_string();
    assert!(
        error.starts_with("Changing the role needs a fresh install"),
        "{error}"
    );
    assert!(hub_env(&f).lines().any(|l| l == "FAMBUDDY_ROLE=sibling"));
}

#[test]
fn roles_parse_strictly_and_hub_env_without_one_is_a_buddy() {
    assert_eq!(Role::parse("sibling").unwrap(), Role::Sibling);
    assert_eq!(Role::parse("buddy").unwrap(), Role::Buddy);
    for value in ["", "Sibling", "headless", "sibling ", "buddy\n"] {
        assert!(Role::parse(value).is_err(), "{value:?}");
    }
    assert_eq!(
        Role::from_environment("FAMBUDDY_DATABASE=x\n").unwrap(),
        Role::Buddy
    );
    assert_eq!(
        Role::from_environment("FAMBUDDY_ROLE=sibling\n").unwrap(),
        Role::Sibling
    );
    assert!(Role::from_environment("FAMBUDDY_ROLE=robot\n").is_err());
    assert_eq!(Role::Sibling.keep(None).unwrap(), Role::Sibling);
    assert!(Role::Buddy.keep(Some(Role::Sibling)).is_err());
}
