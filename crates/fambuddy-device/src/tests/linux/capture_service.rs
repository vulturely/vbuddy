use super::*;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};
static FIXTURE: OnceLock<tempfile::TempDir> = OnceLock::new();
fn fixture() -> (tempfile::TempDir, Configuration) {
    let compiled = FIXTURE.get_or_init(|| {
        let root = tempfile::tempdir().unwrap();
        for (source, output, library) in [
            ("native_abi.rs", "libvosk.so", true),
            ("microphone_process.rs", "arecord", false),
        ] {
            let mut command = Command::new("rustc");
            command.arg("--edition=2021");
            if library {
                command.arg("--crate-type=cdylib");
            }
            let result = command
                .arg(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("tests/fixtures")
                        .join(source),
                )
                .arg("-o")
                .arg(root.path().join(output))
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        root
    });
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("bin")).unwrap();
    // Publish the immutable fixture without a writable executable descriptor.
    fs::hard_link(
        compiled.path().join("arecord"),
        root.path().join("bin/arecord"),
    )
    .unwrap();
    let config = Configuration {
        socket: root.path().join("capture.sock"),
        vosk_library: compiled.path().join("libvosk.so"),
        model: "model".into(),
        speaker_model: "speaker".into(),
        microphone: "fixture".into(),
        ..Default::default()
    };
    (root, config)
}
#[test]
fn capture_service_process_driver() {
    let Some(root) = std::env::var_os("FAMBUDDY_TEST_CAPTURE_SERVICE") else {
        return;
    };
    let root = PathBuf::from(root);
    let config: Configuration =
        serde_json::from_slice(&fs::read(root.join("configuration.json")).unwrap()).unwrap();
    let abi = unsafe { libloading::Library::new(&config.vosk_library).unwrap() };
    let mode = std::env::var("FAMBUDDY_TEST_CAPTURE_MODE").unwrap();
    if mode == "enroll" {
        let vectors = enroll(&config).unwrap();
        assert_eq!(vectors.len(), 3);
        assert_eq!(vectors[0].len(), 128);
    } else {
        run(&config).unwrap();
    }
    for index in 0..4 {
        assert_eq!(
            unsafe {
                abi.get::<unsafe extern "C" fn(usize) -> usize>(b"fixture_count\0")
                    .unwrap()(index)
            },
            0
        );
    }
    let resets = unsafe {
        abi.get::<unsafe extern "C" fn(usize) -> usize>(b"fixture_count\0")
            .unwrap()(4)
    };
    if mode == "run" {
        assert!(resets > 0);
    }
    fs::write(root.join("complete"), "reaped").unwrap();
}
fn child(root: &Path, config: &Configuration, mode: &str) -> std::process::Child {
    fs::write(
        root.join("configuration.json"),
        serde_json::to_vec(config).unwrap(),
    )
    .unwrap();
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "application::services::capture::linux::tests::capture_service_process_driver",
        ])
        .env("FAMBUDDY_TEST_CAPTURE_SERVICE", root)
        .env("FAMBUDDY_TEST_CAPTURE_MODE", mode)
        .env("PATH", root.join("bin"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}
fn finish(mut child: std::process::Child) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("Capture service did not stop");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
#[test]
fn native_capture_sigterm_and_enrollment_reap_mic_and_release_native_models() {
    for mode in ["run", "enroll"] {
        let (root, mut config) = fixture();
        if mode == "enroll" {
            config.microphone = "enroll".into();
        }
        crate::adapters::linux::audio::AudioLease::initialize(&config.socket).unwrap();
        let listener = UnixListener::bind(&config.socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopping);
        let mode_owned = mode.to_owned();
        let server = std::thread::spawn(move || {
            let mut calls = 0;
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut line = String::new();
                        BufReader::new(&mut stream).read_line(&mut line).unwrap();
                        let request: Value = serde_json::from_str(&line).unwrap();
                        assert_eq!(request["action"], "settings");
                        calls += 1;
                        let muted = mode_owned == "enroll" || calls == 1;
                        stream.write_all(&serde_json::to_vec(&serde_json::json!({"authenticated":true,"muted":muted,"paused":false,"wake_word":"hey buddy","talk":null,"voice_feedback":false})).unwrap()).unwrap();
                        stream.write_all(b"\n").unwrap();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("{error}"),
                }
            }
        });
        let mut process = child(root.path(), &config, mode);
        let pid_file = root.path().join("bin/arecord.pid");
        let deadline = Instant::now() + Duration::from_secs(4);
        let pid = loop {
            // Creating the file precedes writing its PID. Readiness requires a
            // complete record, rather than observing the newly created inode.
            if let Ok(text) = fs::read_to_string(&pid_file) {
                if let Ok(pid) = text.parse::<i32>() {
                    break pid;
                }
            }
            if Instant::now() >= deadline {
                let _ = process.kill();
                panic!("Microphone never opened");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if mode == "run" {
            assert_eq!(unsafe { libc::kill(process.id() as i32, libc::SIGTERM) }, 0);
        }
        finish(process);
        stopping.store(true, Ordering::Release);
        server.join().unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "Microphone child leaked");
        assert!(root.path().join("complete").is_file());
    }
}
#[test]
fn capture_host_stop_and_native_preflight_errors_do_not_open_microphone() {
    let (_root, config) = fixture();
    let stop = Arc::new(AtomicBool::new(true));
    run_until(&config, Arc::clone(&stop)).unwrap();
    let mut stopped_camera = config.clone();
    stopped_camera.camera = Some("/dev/video0".into());
    run_until(&stopped_camera, Arc::clone(&stop)).unwrap();
    let mut host = LinuxCaptureHost {
        config: &config,
        stop,
    };
    assert!(!host.running());
    let mut invalid = config.clone();
    invalid.camera = Some("/dev/mem".into());
    assert!(run(&invalid).is_err());
    invalid.camera = None;
    invalid.vosk_library = "/no/such/native-library.so".into();
    assert!(run(&invalid).is_err());
    assert!(enroll(&invalid).is_err());
}
