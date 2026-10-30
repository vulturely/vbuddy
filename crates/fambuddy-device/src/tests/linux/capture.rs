use super::*;
fn program(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("recorder");
    // A child owns the executable writer; parallel parent forks cannot inherit it.
    assert!(std::process::Command::new("sh")
        .args(["-c", "printf '%s' \"$2\" > \"$1\"", "fixture"])
        .arg(&path)
        .arg(format!("#!/bin/sh\n{body}\n"))
        .status()
        .unwrap()
        .success());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}
#[test]
fn microphone_reads_only_bounded_even_pcm_and_reaps_before_lease_release() {
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    let program = program(dir.path(), "exec head -c 3200 /dev/zero");
    let mut microphone = Microphone::open_program(&config, &program)
        .unwrap()
        .unwrap();
    assert_eq!(microphone.read().unwrap().unwrap().len(), 3200);
    drop(microphone);
    // Allow bounded scheduling time for unrelated forked children to exec.
    assert!(AudioLease::acquire(
        &config.socket,
        true,
        Instant::now() + Duration::from_secs(1),
        &|| true
    )
    .unwrap()
    .is_some());
}
#[test]
fn microphone_rejects_odd_empty_and_busy_audio_and_handles_idle_poll() {
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    for body in ["printf x", "exit 0"] {
        let path = program(dir.path(), body);
        let mut microphone = Microphone::open_program(&config, &path).unwrap().unwrap();
        assert!(microphone.read().is_err());
    }
    let path = program(dir.path(), "exec sleep 10");
    let mut microphone = Microphone::open_program(&config, &path).unwrap().unwrap();
    assert!(microphone.read().unwrap().is_none());
    drop(microphone);
    let exclusive = AudioLease::acquire(
        &config.socket,
        true,
        Instant::now() + Duration::from_millis(50),
        &|| true,
    )
    .unwrap()
    .unwrap();
    assert!(Microphone::open_program(&config, &path).unwrap().is_none());
    drop(exclusive);
    assert!(Microphone::open_program(&config, &dir.path().join("missing")).is_err());
}

#[test]
fn authenticated_ipc_denial_drops_and_reaps_an_already_open_microphone() {
    use crate::application::ports::runtime::{CaptureHost, RecognizerInput};
    use serde_json::{json, Value};
    struct Host {
        config: Configuration,
        program: std::path::PathBuf,
        steps: usize,
    }
    impl CaptureHost for Host {
        type Microphone = Microphone;
        fn request(&mut self, value: &Value) -> crate::Result<Value> {
            if value["action"] == "settings" {
                Ok(
                    json!({"authenticated":true,"muted":false,"paused":false,"wake_word":"hey buddy"}),
                )
            } else {
                Err("Capture IPC disconnected".into())
            }
        }
        fn open_microphone(&mut self) -> crate::Result<Option<Microphone>> {
            Microphone::open_program(&self.config, &self.program)
        }
        fn now(&self) -> Instant {
            Instant::now()
        }
        fn wait(&mut self, _: Duration) {}
        fn running(&mut self) -> bool {
            if self.steps == 0 {
                return false;
            }
            self.steps -= 1;
            true
        }
    }
    struct Recognizer;
    impl RecognizerInput for Recognizer {
        fn accept(&mut self, _: &[u8]) -> crate::Result<Option<Vec<u8>>> {
            Ok(Some(b"{}".to_vec()))
        }
        fn reset(&mut self) {}
    }
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    let program = program(dir.path(), "head -c 3200 /dev/zero; exec sleep 10");
    let mut host = Host {
        config: config.clone(),
        program,
        steps: 1,
    };
    assert!(crate::application::services::capture::runtime::run(
        &config,
        &mut Recognizer,
        &mut host
    )
    .is_ok());
    assert!(AudioLease::acquire(
        &config.socket,
        true,
        Instant::now() + Duration::from_secs(1),
        &|| true
    )
    .unwrap()
    .is_some());
}
