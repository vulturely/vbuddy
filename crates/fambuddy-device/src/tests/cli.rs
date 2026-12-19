use super::*;
use std::io;
fn arguments(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}
#[test]
fn named_options_reject_missing_values_unknown_keys_and_duplicate_required_values() {
    for values in [
        vec!["positional"],
        vec!["--config"],
        vec!["--config", "--other"],
    ] {
        assert!(Options::parse(&arguments(&values)).is_err());
    }
    let options = Options::parse(&arguments(&[
        "--download",
        "--no-browser",
        "--config",
        "one",
        "--config",
        "two",
        "--lan",
        "10.0.0.0/8",
        "--lan",
        "192.168.0.0/16",
    ]))
    .unwrap();
    assert!(options.flag("--download"));
    assert!(options.flag("--no-browser"));
    assert!(options.get("--missing").is_err());
    assert!(options.get("--config").is_err());
    assert_eq!(options.optional("--config"), Some("one"));
    assert_eq!(options.optional("--missing"), None);
    assert_eq!(
        options.path("--missing", "fallback"),
        PathBuf::from("fallback")
    );
    assert_eq!(options.path("--config", "fallback"), PathBuf::from("one"));
    assert!(options.only(&["--config"]).is_err());
    assert!(options
        .only(&["--download", "--no-browser", "--config", "--lan"])
        .is_err());
    assert_eq!(options.values["--lan"], ["10.0.0.0/8", "192.168.0.0/16"]);
    let empty = Options::parse(&[]).unwrap();
    assert!(!empty.flag("--download"));
    assert!(empty.only(&[]).is_ok());
}
#[test]
fn native_dispatch_rejects_invalid_inputs_before_network_hardware_or_privileged_writes() {
    for values in [
        vec!["unknown"],
        vec!["agent"],
        vec!["capture"],
        vec!["enroll"],
        vec!["agent", "--config", "/missing/config"],
        vec!["capture", "--config", "/missing/config"],
        vec!["enroll", "--config", "/missing/config"],
        vec!["listen-test", "--config", "/missing/config"],
        vec!["listen-test", "--seconds", "soon"],
        vec!["display", "--port", "invalid"],
        vec!["tcp-probe", "--address", "invalid", "--port", "1"],
        vec!["tcp-probe", "--address", "127.0.0.1", "--port", "invalid"],
        vec!["gateway-status", "--config", "/missing/config"],
        // FamBuddy no longer reaches Vulture for AI; the old option is refused, not ignored.
        vec![
            "provision",
            "--address",
            "192.168.1.2",
            "--lan",
            "192.168.1.0/24",
            "--hostname",
            "buddy.local",
            "--app-origin",
            "https://app.example",
            "--vulture-origin",
            "https://vulture.example",
        ],
        vec!["upgrade", "--vulture-origin", "https://vulture.example"],
        vec![
            "provision",
            "--address",
            "127.0.0.1",
            "--lan",
            "127.0.0.0/8",
            "--hostname",
            "buddy.local",
            "--app-origin",
            "http://unsafe",
        ],
        vec![
            "install-system",
            "--address",
            "127.0.0.1",
            "--lan",
            "127.0.0.0/8",
            "--hostname",
            "buddy.local",
            "--app-origin",
            "http://unsafe",
        ],
        vec![
            "upgrade",
            "--app-origin",
            "http://unsafe",
            "--lan",
            "127.0.0.0/8",
        ],
        vec!["upgrade", "--app-origin", "http://unsafe"],
        vec!["verify-installed", "--unknown", "value"],
        vec!["update", "--check-only", "--unknown", "value"],
        vec!["verify-installed"],
        vec![
            "voice-model",
            "--directory",
            "/proc/fambuddy-test-cannot-exist",
            "--download",
        ],
        vec!["voice-model", "--directory", "/missing/models"],
        vec![
            "install-models",
            "--directory",
            "/proc/fambuddy-test-cannot-exist",
        ],
        vec!["indicator", "--led", "/missing/led"],
        vec!["firewall"],
        vec!["firewall", "--lan", "10.0.0.0/8"],
        vec![
            "firewall",
            "--lan",
            "10.0.0.0/8",
            "--provider-ip",
            "invalid",
        ],
        vec![
            "firewall",
            "--lan",
            "10.0.0.0/8",
            "--provider-ip",
            "8.8.8.8",
            "--output",
            "/proc/fambuddy-test-cannot-exist",
        ],
    ] {
        assert!(run(arguments(&values)).is_err(), "{values:?}");
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    assert!(run(arguments(&[
        "tcp-probe",
        "--address",
        "127.0.0.1",
        "--port",
        &port
    ]))
    .is_ok());
    let options = Options::parse(&arguments(&[
        "--relay-origin",
        "https://relay.example",
        "--turn-url",
        "turns:turn.example:5349",
        "--turn-url",
        "turn:turn.example:3478",
        "--camera-device",
        "/dev/video0",
    ]))
    .unwrap();
    let media = media_options(&options);
    assert_eq!(media.relay_origin.as_deref(), Some("https://relay.example"));
    assert_eq!(media.turn_urls.unwrap().len(), 2);
    assert_eq!(media.camera_device.as_deref(), Some("/dev/video0"));
}

struct Recorder {
    calls: std::cell::RefCell<Vec<Command>>,
    reply: std::cell::Cell<u8>,
}
impl CommandServices for Recorder {
    fn execute(&self, command: Command, output: &mut dyn Write) -> Result<Output> {
        let speech = matches!(command, Command::Synthesize { .. });
        self.calls.borrow_mut().push(command);
        if self.reply.get() == 4 {
            return Err("service rejected command".into());
        }
        if speech {
            output.write_all(b"native-pcm")?;
            output.flush()?;
            return Ok(Output::Silent);
        }
        Ok(match self.reply.get() {
            0 => Output::Silent,
            1 => Output::Text("service result".into()),
            2 => Output::Json(serde_json::json!({"paired":true})),
            5 => Output::Upgrade(crate::domain::deployment::UpgradeOutcome {
                message: "Upgraded.".into(),
                backup: "/backup".into(),
                devices: vec![],
            }),
            _ => Output::Lines(vec!["first".into(), "second".into()]),
        })
    }
}
#[test]
fn every_command_dispatches_typed_inputs_and_preserves_media_and_path_options() {
    let service = Recorder {
        calls: Default::default(),
        reply: std::cell::Cell::new(0),
    };
    for (args, expected) in [
        (vec!["agent", "--config", "agent.json"], "Agent"),
        (vec!["capture", "--config", "capture.json"], "enroll: false"),
        (vec!["enroll", "--config", "capture.json"], "enroll: true"),
        (
            vec!["listen-test", "--config", "capture.json", "--seconds", "20"],
            "seconds: 20",
        ),
        (
            vec![
                "display",
                "--socket",
                "/run/test/display.sock",
                "--assets",
                "/assets",
                "--port",
                "8080",
                "--no-browser",
            ],
            "no_browser: true",
        ),
        (vec!["display"], "port: 0"),
        (
            vec![
                "synthesize",
                "--model",
                "voice.onnx",
                "--espeak-data",
                "/data",
                "--volume",
                "40",
            ],
            "volume: 40",
        ),
        (
            vec!["tcp-probe", "--address", "127.0.0.1", "--port", "44"],
            "127.0.0.1:44",
        ),
        (
            vec!["gateway-status", "--config", "agent.json"],
            "GatewayStatus",
        ),
        (
            vec![
                "provision",
                "--address",
                "192.168.1.2",
                "--lan",
                "192.168.1.0/24",
                "--hostname",
                "buddy.local",
                "--app-origin",
                "https://app.example",
                "--relay-origin",
                "https://relay.example",
                "--turn-url",
                "turns:turn.example",
                "--camera-device",
                "/dev/video1",
            ],
            "repo: None",
        ),
        (
            vec![
                "install-system",
                "--repo",
                "/reviewed",
                "--address",
                "192.168.1.2",
                "--lan",
                "192.168.1.0/24",
                "--hostname",
                "buddy.local",
                "--app-origin",
                "https://app.example",
            ],
            "/reviewed",
        ),
        (
            vec![
                "upgrade",
                "--app-origin",
                "https://app.example",
                "--lan",
                "192.168.1.0/24",
                "--lan",
                "10.0.0.0/8",
                "--repo",
                "/repo",
                "--binary",
                "/hub",
                "--device-binary",
                "/device",
                "--models",
                "/models",
            ],
            "/device",
        ),
        (vec!["verify-installed"], "VerifyInstalled"),
        (vec!["update"], "check_only: false"),
        (vec!["update", "--check-only"], "check_only: true"),
        (vec!["voice-model", "--download"], "download: true"),
        (vec!["voice-model"], "download: false"),
        (
            vec!["install-models", "--directory", "/models"],
            "InstallModels",
        ),
        (vec!["indicator"], "/sys/class/leds/ACT"),
        (
            vec![
                "firewall",
                "--lan",
                "192.168.1.0/24",
                "--provider-ip",
                "8.8.8.8",
                "--provider-ip",
                "1.1.1.1",
                "--output",
                "/rules",
            ],
            "1.1.1.1",
        ),
        (
            vec![
                "benchmark-voice",
                "--models",
                "/models",
                "--espeak-data",
                "/data",
            ],
            "BenchmarkVoice",
        ),
        (
            vec![
                "benchmark",
                "--model",
                "/vosk",
                "--speaker-model",
                "/speaker",
                "--voice-model",
                "/voice",
                "--espeak-data",
                "/data",
            ],
            "/speaker",
        ),
        (vec!["benchmark-recognition"], "BenchmarkRecognition"),
    ] {
        let mut output = Vec::new();
        run_with(
            arguments(&args),
            &service,
            &mut b"hello".as_slice(),
            &mut output,
        )
        .unwrap();
        let calls = service.calls.borrow();
        assert!(
            format!("{:?}", calls.last().unwrap()).contains(expected),
            "{args:?}: {calls:?}"
        );
        assert_eq!(
            output,
            if args[0] == "synthesize" {
                b"native-pcm".as_slice()
            } else {
                b""
            }
        );
    }
    let calls = service.calls.borrow();
    if let Command::Provision { inputs, .. } = &calls[9] {
        assert_eq!(inputs.media.camera_device.as_deref(), Some("/dev/video1"));
        assert_eq!(
            inputs.media.turn_urls.as_ref().unwrap(),
            &["turns:turn.example"]
        );
    } else {
        panic!("provision input lost");
    }
}
#[test]
fn cli_formats_service_outputs_and_propagates_service_input_output_failures() {
    let service = Recorder {
        calls: Default::default(),
        reply: std::cell::Cell::new(0),
    };
    for (reply, expected) in [
        (0, ""),
        (1, "service result\n"),
        (2, "{\"paired\":true}"),
        (3, "first\nsecond\n"),
        (5, "Upgraded. Backup: /backup\n"),
    ] {
        service.reply.set(reply);
        let mut output = Vec::new();
        run_with(
            arguments(&["verify-installed"]),
            &service,
            &mut io::empty(),
            &mut output,
        )
        .unwrap();
        assert_eq!(output, expected.as_bytes());
    }
    service.reply.set(4);
    assert!(run_with(
        arguments(&["verify-installed"]),
        &service,
        &mut io::empty(),
        &mut Vec::new()
    )
    .is_err());
    assert!(run_with(vec![], &service, &mut io::empty(), &mut Vec::new()).is_err());
    struct FailedIo;
    impl Read for FailedIo {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read failure"))
        }
    }
    impl Write for FailedIo {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("write failure"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("flush failure"))
        }
    }
    let calls = service.calls.borrow().len();
    assert!(run_with(
        arguments(&["synthesize", "--model", "voice"]),
        &service,
        &mut FailedIo,
        &mut Vec::new()
    )
    .is_err());
    assert_eq!(
        service.calls.borrow().len(),
        calls,
        "failed input must not invoke service"
    );
    for reply in [0, 1, 2, 3, 5] {
        service.reply.set(reply);
        assert!(run_with(
            arguments(&["verify-installed"]),
            &service,
            &mut io::empty(),
            &mut FailedIo
        )
        .is_err());
    }
}

#[test]
fn every_command_rejects_unknown_options_and_required_inputs_before_service_dispatch() {
    let service = Recorder {
        calls: Default::default(),
        reply: std::cell::Cell::new(0),
    };
    for command in [
        "agent",
        "capture",
        "enroll",
        "display",
        "synthesize",
        "tcp-probe",
        "gateway-status",
        "provision",
        "install-system",
        "upgrade",
        "verify-installed",
        "voice-model",
        "install-models",
        "indicator",
        "firewall",
        "benchmark-voice",
        "benchmark",
        "benchmark-recognition",
    ] {
        assert!(
            run_with(
                arguments(&[command, "--unexpected", "value"]),
                &service,
                &mut io::empty(),
                &mut Vec::new()
            )
            .is_err(),
            "{command} ignored an unknown option"
        );
    }
    for args in [
        vec!["synthesize"],
        vec!["synthesize", "--model", "voice", "--volume", "101"],
        vec!["synthesize", "--model", "voice", "--volume", "loud"],
        vec!["gateway-status"],
        vec!["tcp-probe"],
        vec!["tcp-probe", "--address", "127.0.0.1"],
        vec!["provision"],
        vec!["provision", "--address", "192.168.1.2"],
        vec![
            "provision",
            "--address",
            "192.168.1.2",
            "--lan",
            "192.168.1.0/24",
        ],
        vec![
            "provision",
            "--address",
            "192.168.1.2",
            "--lan",
            "192.168.1.0/24",
            "--hostname",
            "buddy.local",
        ],
        vec![
            "firewall",
            "--lan",
            "192.168.1.0/24",
            "--provider-ip",
            "8.8.8.8",
        ],
        vec!["agent", "--config", "one", "--config", "two"],
        vec!["display", "--no-browser", "--no-browser"],
    ] {
        assert!(
            run_with(
                arguments(&args),
                &service,
                &mut io::empty(),
                &mut Vec::new()
            )
            .is_err(),
            "{args:?}"
        );
    }
    assert!(
        service.calls.borrow().is_empty(),
        "invalid presentation input must never invoke a command service"
    );
}

#[test]
fn installer_cli_leaves_network_resolution_and_upgrade_defaults_to_services() {
    let service = Recorder {
        calls: Default::default(),
        reply: Default::default(),
    };
    for values in [
        vec!["install-system", "--app-origin", "https://parent.example"],
        vec![
            "install-system",
            "--app-origin",
            "https://parent.example",
            "--interface",
            "wlan0",
        ],
        vec!["upgrade"],
    ] {
        run_with(
            arguments(&values),
            &service,
            &mut io::empty(),
            &mut Vec::new(),
        )
        .unwrap();
    }
    let calls = service.calls.borrow();
    for (index, interface) in [(0, None), (1, Some("wlan0"))] {
        let Command::Provision { inputs, .. } = &calls[index] else {
            panic!("expected provisioning");
        };
        assert_eq!(inputs.interface.as_deref(), interface);
        assert!(inputs.address.is_empty() && inputs.lan.is_empty() && inputs.hostname.is_empty());
    }
    let Command::Upgrade(options) = &calls[2] else {
        panic!("expected upgrade");
    };
    assert!(options.networks.is_empty() && options.app_origin.is_empty());
    drop(calls);
    assert!(run_with(
        arguments(&[
            "tcp-probe",
            "--address",
            "127.0.0.1",
            "--port",
            "1",
            "--interface",
            "eth0"
        ]),
        &service,
        &mut io::empty(),
        &mut Vec::new()
    )
    .is_err());
}

#[test]
fn one_command_installer_and_screen_options_parse_into_typed_commands() {
    use crate::domain::hardware::ScreenChoice;
    let service = Recorder {
        calls: Default::default(),
        reply: Default::default(),
    };
    for values in [
        vec!["install-system", "--auto", "--repo", "/staging/bundle"],
        vec![
            "install-system",
            "--auto",
            "--screen",
            "--redetect",
            "--app-origin",
            "https://parent.example",
            "--lan",
            "10.0.0.0/24",
            "--lan",
            "fc00::/64",
        ],
        vec!["install-system", "--no-screen", "--auto"],
        vec!["install-system", "--auto", "--enable-listening"],
        vec!["install-system", "--auto", "--disable-listening"],
        vec!["screen", "--on"],
        vec!["screen", "--off"],
    ] {
        run_with(
            arguments(&values),
            &service,
            &mut io::empty(),
            &mut Vec::new(),
        )
        .unwrap();
    }
    let calls = service.calls.borrow();
    let auto = |index: usize| match &calls[index] {
        Command::AutoInstall(options) => options.clone(),
        _ => panic!("expected the one-command installer"),
    };
    let first = auto(0);
    assert_eq!(first.repo, PathBuf::from("/staging/bundle"));
    assert_eq!(first.screen, ScreenChoice::Auto);
    assert!(!first.redetect && first.provision.app_origin.is_empty());
    let second = auto(1);
    assert_eq!(second.screen, ScreenChoice::On);
    assert!(second.redetect);
    assert_eq!(second.provision.app_origin, "https://parent.example");
    assert_eq!(second.provision.lan, "10.0.0.0/24");
    assert_eq!(second.networks, ["10.0.0.0/24", "fc00::/64"]);
    assert_eq!(auto(2).screen, ScreenChoice::Off);
    assert_eq!(first.listening, None);
    assert_eq!(auto(3).listening, Some(true));
    assert_eq!(auto(4).listening, Some(false));
    assert!(matches!(calls[5], Command::Screen { enable: true }));
    assert!(matches!(calls[6], Command::Screen { enable: false }));
    drop(calls);
    for args in [
        vec!["install-system", "--auto", "--screen", "--no-screen"],
        vec![
            "install-system",
            "--auto",
            "--enable-listening",
            "--disable-listening",
        ],
        vec!["install-system", "--enable-listening"],
        vec![
            "install-system",
            "--app-origin",
            "https://p.example",
            "--screen",
        ],
        vec!["install-system", "--auto", "--binary", "hub"],
        vec!["screen"],
        vec!["screen", "--on", "--off"],
        vec!["screen", "--on", "--auto"],
    ] {
        assert!(
            run_with(
                arguments(&args),
                &service,
                &mut io::empty(),
                &mut Vec::new()
            )
            .is_err(),
            "{args:?}"
        );
    }
    assert_eq!(service.calls.borrow().len(), 7);
}

#[test]
fn the_role_parses_on_install_and_upgrade_and_anything_else_is_refused() {
    use crate::domain::deployment::Role;
    let service = Recorder {
        calls: Default::default(),
        reply: Default::default(),
    };
    for values in [
        vec!["install-system", "--auto", "--role", "sibling"],
        vec!["install-system", "--auto"],
        vec![
            "install-system",
            "--role",
            "sibling",
            "--app-origin",
            "https://parent.example",
        ],
        vec!["upgrade", "--role", "buddy"],
    ] {
        run_with(
            arguments(&values),
            &service,
            &mut io::empty(),
            &mut Vec::new(),
        )
        .unwrap();
    }
    let calls = service.calls.borrow();
    let Command::AutoInstall(sibling) = &calls[0] else {
        panic!("expected the one-command installer");
    };
    assert_eq!(sibling.provision.role, Some(Role::Sibling));
    let Command::AutoInstall(unchosen) = &calls[1] else {
        panic!("expected the one-command installer");
    };
    assert_eq!(unchosen.provision.role, None);
    let Command::Provision { inputs, repo } = &calls[2] else {
        panic!("expected the manual installer");
    };
    assert!(repo.is_some());
    assert_eq!(inputs.role, Some(Role::Sibling));
    let Command::Upgrade(upgrade) = &calls[3] else {
        panic!("expected upgrade");
    };
    assert_eq!(upgrade.role, Some(Role::Buddy));
    drop(calls);
    for values in [
        vec!["install-system", "--auto", "--role", "headless"],
        vec!["install-system", "--auto", "--role", "Sibling"],
        vec!["install-system", "--auto", "--role"],
        vec![
            "install-system",
            "--auto",
            "--role",
            "sibling",
            "--role",
            "buddy",
        ],
        vec!["upgrade", "--role", "robot"],
        // Provisioning alone never chooses the role.
        vec![
            "provision",
            "--role",
            "sibling",
            "--app-origin",
            "https://parent.example",
        ],
    ] {
        assert!(
            run_with(
                arguments(&values),
                &service,
                &mut io::empty(),
                &mut Vec::new()
            )
            .is_err(),
            "{values:?}"
        );
    }
    assert_eq!(service.calls.borrow().len(), 4);
}
