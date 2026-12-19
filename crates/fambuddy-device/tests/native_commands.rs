#![cfg(all(feature = "linux", target_os = "linux"))]
//! The native command host's effects that need no device: every command reaches its
//! adapter, and on a machine without an installation, root, models or hardware each one
//! refuses before it changes anything or touches the network.
use fambuddy_device::{
    adapters::linux::commands::NativeCommands,
    application::ports::commands::NativeCommandHost,
    domain::{
        commands::ViewerOptions,
        configuration::Configuration,
        deployment::{
            MediaOptions, ProvisionOptions, UpgradeOptions, VOICE_ARTIFACTS, VOSK_ARTIFACTS,
        },
        hardware::{AutoOptions, ScreenChoice},
    },
};
use std::net::TcpListener;

fn host() -> NativeCommands {
    NativeCommands::new().unwrap()
}
/// Inputs that skip LAN discovery, with an app address no installer accepts.
fn provision_options() -> ProvisionOptions {
    ProvisionOptions {
        interface: None,
        address: "192.168.1.20".into(),
        lan: "192.168.1.0/24".into(),
        hostname: "buddy.local".into(),
        app_origin: String::new(),
        media: MediaOptions::default(),
        hardware: None,
        role: None,
    }
}

#[test]
fn reachability_probe_reports_a_listening_and_a_closed_port() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = listener.local_addr().unwrap();
    host().probe(open).unwrap();
    drop(listener);
    assert!(host().probe(open).is_err());
}

#[test]
fn enrollment_display_and_speech_refuse_missing_native_parts() {
    let directory = tempfile::tempdir().unwrap();
    let host = host();
    let config = Configuration {
        socket: directory.path().join("capture.sock"),
        vosk_library: directory.path().join("missing-native-vosk.so"),
        ..Default::default()
    };
    assert!(host.enroll(&config).is_err());
    // No agent to ask whether listening is on: nothing is recorded.
    assert!(host.listen_test(&config, 1).is_err());
    // A viewer without built display assets has nothing to serve.
    let error = host
        .display(ViewerOptions {
            socket: directory.path().join("display.sock"),
            assets: directory.path().to_path_buf(),
            port: 0,
            no_browser: true,
        })
        .unwrap_err();
    assert!(error.to_string().contains("display assets"), "{error}");
    // Nothing is spoken for an empty text, and no audio is written.
    let mut audio = Vec::new();
    let error = host
        .synthesize(
            &directory.path().join("voice.onnx"),
            " ",
            directory.path(),
            &mut audio,
        )
        .unwrap_err();
    assert!(error.to_string().contains("speech"), "{error}");
    assert!(audio.is_empty());
}

#[test]
fn installation_commands_refuse_without_an_installation_or_valid_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let host = host();
    for enable in [true, false] {
        assert!(host.screen(enable).is_err());
    }
    // CI runs tests as an unprivileged user. Never exercise the default-path
    // administrative commands as root, where they could reach a real installation.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    for repo in [None, Some(directory.path())] {
        let error = host.provision(repo, &provision_options()).unwrap_err();
        assert!(!error.to_string().is_empty());
    }
    let mut progress = Vec::new();
    let error = host
        .auto_install(
            &AutoOptions {
                repo: directory.path().to_path_buf(),
                provision: provision_options(),
                networks: vec![],
                screen: ScreenChoice::Auto,
                redetect: false,
                listening: None,
            },
            &mut progress,
        )
        .unwrap_err();
    assert!(!error.to_string().is_empty());
    assert!(progress.is_empty());
    assert!(host
        .upgrade(&UpgradeOptions {
            repo: directory.path().to_path_buf(),
            hub_binary: directory.path().join("fambuddy-hub"),
            device_binary: directory.path().join("fambuddy-device"),
            models: directory.path().join("models"),
            app_origin: String::new(),
            networks: vec!["192.168.1.0/24".into()],
            media: MediaOptions::default(),
            hardware: None,
            role: None,
        })
        .is_err());
    let error = host.verify().unwrap_err();
    assert!(error.to_string().contains("administrator"), "{error}");
    let rules = directory.path().join("fambuddy.nft");
    let error = host
        .firewall(&["192.168.1.0/24".into()], &[], &rules)
        .unwrap_err();
    assert!(error.to_string().contains("root"), "{error}");
    assert!(!rules.exists());
}

#[test]
fn model_commands_check_what_is_on_disk_before_downloading_anything() {
    let directory = tempfile::tempdir().unwrap();
    let host = host();
    let voice = directory.path().join("voice");
    // Nothing there to validate.
    assert!(host.voice_model(&voice, false).is_err());
    // Already downloaded, but not the reviewed voice: refused without a download.
    std::fs::create_dir_all(&voice).unwrap();
    for (name, _) in VOICE_ARTIFACTS {
        std::fs::write(voice.join(name), b"not the reviewed voice").unwrap();
    }
    let error = host.voice_model(&voice, true).unwrap_err();
    assert!(error.to_string().contains("checksum"), "{error}");
    let speech = directory.path().join("speech");
    std::fs::create_dir_all(&speech).unwrap();
    for (name, _) in VOSK_ARTIFACTS {
        std::fs::write(speech.join(format!("{name}.zip")), b"not a model").unwrap();
    }
    let error = host.install_models(&speech).unwrap_err();
    assert!(error.to_string().contains("checksum"), "{error}");
    for (name, _) in VOSK_ARTIFACTS {
        assert!(!speech.join(name).exists());
    }
}

#[test]
fn indicator_refuses_a_missing_led() {
    let directory = tempfile::tempdir().unwrap();
    let led = directory.path().join("missing-led");
    assert!(host()
        .indicator(&directory.path().join("status.json"), &led)
        .is_err());
    assert!(!led.exists());
}
