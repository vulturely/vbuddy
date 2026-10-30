use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    sync::OnceLock,
};
static BINARY: OnceLock<tempfile::TempDir> = OnceLock::new();
fn fixture(mode: &str) -> (tempfile::TempDir, PathBuf) {
    let binary = BINARY.get_or_init(|| {
        let directory = tempfile::tempdir().unwrap();
        let output = Command::new("rustc")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/camera_process.rs"))
            .arg("-o")
            .arg(directory.path().join("camera"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        directory
    });
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("camera");
    // Both directories share the temporary filesystem. Linking the immutable
    // binary avoids writer descriptors inherited by concurrent fork/exec tests.
    std::fs::hard_link(binary.path().join("camera"), &path).unwrap();
    std::fs::write(path.with_extension("mode"), mode).unwrap();
    (directory, path)
}
#[test]
fn native_camera_process_reads_partial_frames_reaps_and_expires_without_authority() {
    for mode in ["frame", "partial"] {
        let (_directory, path) = fixture(mode);
        let mut source = NativeFrames::open("/dev/video0", &path, Shot::Live).unwrap();
        let pid = source.child.id() as i32;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut bytes = Vec::new();
        while bytes.len() < 14 {
            if let Some(chunk) = source.read().unwrap() {
                bytes.extend(chunk);
            }
            assert!(Instant::now() < deadline);
        }
        validate_jpeg(&bytes).unwrap();
        source.authorize();
        std::thread::sleep(Duration::from_millis(100));
        source.authorize();
        assert!(source.child.try_wait().unwrap().is_none());
        drop(source);
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }
    let (_directory, path) = fixture("stall");
    let mut source = NativeFrames::open("/dev/video0", &path, Shot::Live).unwrap();
    assert!(source.read().unwrap().is_none());
    std::thread::sleep(Duration::from_millis(300));
    assert!(source.child.try_wait().unwrap().is_some());
    assert!(source.read().is_err());
    let (_directory, path) = fixture("eof");
    let mut source = NativeFrames::open("/dev/video0", &path, Shot::Live).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while source.read().unwrap_or(None).is_none() {
        if source.child.try_wait().unwrap().is_some() {
            break;
        }
        assert!(Instant::now() < deadline);
    }
    assert!(source.read().is_err());
    assert!(NativeFrames::open(
        "/dev/video0",
        Path::new("/nonexistent-fambuddy-camera"),
        Shot::Still
    )
    .is_err());
}
#[test]
fn native_camera_host_uses_readonly_settings_and_bounded_frame_ipc() {
    let (directory, path) = fixture("frame");
    let config = crate::domain::configuration::Configuration {
        socket: directory.path().join("capture.sock"),
        ..Default::default()
    };
    let listener = UnixListener::bind(&config.socket).unwrap();
    let worker = std::thread::spawn(move || {
        for action in ["settings", "video", "reading"] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream).read_line(&mut line).unwrap();
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(value["action"], action);
            if action == "video" {
                assert_eq!(value["session"], "trusted");
            }
            if action == "reading" {
                // Only the request id and the text; never the photo.
                assert_eq!(
                    value,
                    serde_json::json!({"action":"reading","request":"request","text":"The cat sat."})
                );
            }
            stream.write_all(b"{\"ok\":true}\n").unwrap();
        }
    });
    let mut host = NativeHost {
        config: &config,
        program: path,
        stopped: Arc::new(AtomicBool::new(false)),
        reader: crate::adapters::linux::ocr::Tesseract::default(),
    };
    assert!(host.settings().unwrap()["ok"].as_bool().unwrap());
    let mut source = host.open("/dev/video0", Shot::Live).unwrap();
    source.authorize();
    host.publish("trusted", vec![255, 216, 255, 217]).unwrap();
    host.deliver("request", "The cat sat.").unwrap();
    host.reader.program = "/nonexistent-fambuddy-reader".into();
    assert!(host.read_text(&[255, 216, 255, 217]).is_err());
    assert!(host.running());
    host.stopped.store(true, Ordering::Release);
    assert!(!host.running());
    let before = host.now();
    host.wait(Duration::from_millis(1));
    assert!(host.now() >= before);
    drop(source);
    worker.join().unwrap();
    assert!(capture(config).is_ok());
    let config = crate::domain::configuration::Configuration {
        camera: Some("/dev/mem".into()),
        ..Default::default()
    };
    assert!(capture(config).is_err());
}

#[test]
fn camera_controller_explicit_stop_reaps_v4l2_process_before_return() {
    let (directory, program) = fixture("frame");
    let config = crate::domain::configuration::Configuration {
        socket: directory.path().join("capture.sock"),
        camera: Some("/dev/video0".into()),
        ..Default::default()
    };
    let listener = UnixListener::bind(&config.socket).unwrap();
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&stopped);
    let worker = std::thread::spawn(move || {
        for action in ["settings", "settings", "video"] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream).read_line(&mut line).unwrap();
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(value["action"], action);
            let response = if action == "settings" {
                serde_json::json!({"authenticated":true,"muted":false,"paused":false,"camera_enabled":true,"camera_session":"trusted","talk":"trusted"})
            } else {
                stop.store(true, Ordering::Release);
                serde_json::json!({"ok":true})
            };
            stream
                .write_all(&serde_json::to_vec(&response).unwrap())
                .unwrap();
            stream.write_all(b"\n").unwrap();
        }
    });
    let mut host = NativeHost {
        config: &config,
        program: program.clone(),
        stopped,
        reader: crate::adapters::linux::ocr::Tesseract::default(),
    };
    crate::application::services::capture::camera::run(&mut host, config.camera.as_deref())
        .unwrap();
    worker.join().unwrap();
    let pid = std::fs::read_to_string(program.with_extension("pid"))
        .unwrap()
        .parse::<i32>()
        .unwrap();
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "V4L2 child survived explicit stop"
    );
}
#[test]
fn abrupt_parent_exit_cannot_leave_camera_device_open() {
    const PROGRAM: &str = "FAMBUDDY_TEST_CAMERA_PARENT_PROGRAM";
    if let Some(program) = std::env::var_os(PROGRAM) {
        let mut source =
            NativeFrames::open("/dev/video0", Path::new(&program), Shot::Live).unwrap();
        loop {
            source.authorize();
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let (_directory, program) = fixture("stall");
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "adapters::linux::camera::tests::abrupt_parent_exit_cannot_leave_camera_device_open",
        ])
        .env(PROGRAM, &program)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let pid = loop {
        if let Ok(text) = std::fs::read_to_string(program.with_extension("pid")) {
            if let Ok(pid) = text.parse::<i32>() {
                break pid;
            }
        }
        if Instant::now() >= deadline {
            let _ = parent.kill();
            panic!("Camera child never started");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    parent.kill().unwrap();
    parent.wait().unwrap();
    loop {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => break,
            Ok(stat)
                if stat
                    .split(") ")
                    .nth(1)
                    .is_some_and(|value| value.starts_with('Z')) =>
            {
                break
            }
            _ => {}
        }
        assert!(
            Instant::now() < deadline,
            "Camera survived abrupt parent death"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
