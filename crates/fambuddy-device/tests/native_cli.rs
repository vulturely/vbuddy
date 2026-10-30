#![cfg(all(feature = "linux", target_os = "linux"))]
use std::{
    io::Write,
    process::{Command, Stdio},
};
fn invoke(arguments: &[&str], input: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fambuddy-device"))
        .args(arguments)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}
#[test]
fn native_executable_help_error_and_bounded_stdin_contract() {
    for arguments in [vec![], vec!["--help"], vec!["help"]] {
        let output = invoke(&arguments, &[]);
        assert!(output.status.success());
        assert!(String::from_utf8(output.stdout)
            .unwrap()
            .contains("Buddy native device"));
    }
    assert!(!invoke(&["unknown-command"], &[]).status.success());
    let output = invoke(&["synthesize", "--model", "model"], &vec![b'x'; 8001]);
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("Speech exceeds limit"));
    assert!(!invoke(&["synthesize", "--model", "model"], &[0xff])
        .status
        .success());
    assert!(!invoke(&["synthesize", "--model", "model"], b"")
        .status
        .success());
    assert!(
        invoke(&["display"], &[]).status.success(),
        "headless display is optional"
    );
}

#[test]
fn synthesize_command_emits_only_native_pcm_and_honors_explicit_phonemizer_data() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new("rustc")
        .args([
            "--edition=2021",
            "--crate-type=cdylib",
            "--crate-name",
            "native_abi",
        ])
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native_abi.rs"))
        .arg("-o")
        .arg(directory.path().join("libpiper.so"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_fambuddy-device"))
        .args([
            "synthesize",
            "--model",
            "model",
            "--espeak-data",
            "test-data",
        ])
        .env("LD_LIBRARY_PATH", directory.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"success").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected = [-32767i16, -32767, -16384, 0, 16384, 32767, 32767]
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(output.stdout, expected, "stdout must contain PCM only");
}

#[test]
fn enrollment_command_runs_native_abi_and_reports_three_samples_without_hardware() {
    use std::{
        fs,
        io::BufRead,
        os::unix::net::UnixListener,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
        time::Duration,
    };
    let directory = tempfile::tempdir().unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let library = directory.path().join("libvosk.so");
    let bin = directory.path().join("bin");
    fs::create_dir(&bin).unwrap();
    for (source, output, shared) in [
        (fixture.join("native_abi.rs"), library.clone(), true),
        (fixture.join("native_pcm.rs"), bin.join("arecord"), false),
    ] {
        let mut command = Command::new("rustc");
        command.args(["--edition=2021", "--crate-name", "native_cli_fixture"]);
        if shared {
            command.arg("--crate-type=cdylib");
        }
        let output = command.arg(source).arg("-o").arg(output).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let socket = directory.path().join("capture.sock");
    fambuddy_device::adapters::linux::audio::AudioLease::initialize(&socket).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        while !done.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(1)))
                        .unwrap();
                    let mut line = String::new();
                    std::io::BufReader::new(&stream)
                        .read_line(&mut line)
                        .unwrap();
                    assert_eq!(
                        serde_json::from_str::<serde_json::Value>(&line).unwrap()["action"],
                        "settings"
                    );
                    stream
                        .write_all(b"{\"authenticated\":true,\"muted\":true,\"paused\":false}\n")
                        .unwrap();
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(error) => panic!("{error}"),
            }
        }
    });
    let config = directory.path().join("capture.json");
    fs::write(
        &config,
        serde_json::to_vec(&fambuddy_device::domain::configuration::Configuration {
            socket,
            vosk_library: library,
            model: "model".into(),
            speaker_model: "speaker".into(),
            microphone: "fixture-mic".into(),
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fambuddy-device"))
        .arg("enroll")
        .arg("--config")
        .arg(config)
        .env("PATH", &bin)
        .output()
        .unwrap();
    stop.store(true, Ordering::Release);
    server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<Vec<f64>> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(samples.len(), 3);
    assert!(samples.iter().all(|sample| sample == &vec![0.25; 128]));
}
