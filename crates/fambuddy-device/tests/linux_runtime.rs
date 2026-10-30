#![cfg(all(feature = "linux", target_os = "linux"))]
use fambuddy_device::adapters::linux::{
    audio::AudioLease,
    camera::validate_jpeg,
    ipc::{peer_uid, request},
};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{symlink, MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    process::{Command, Stdio},
    time::{Duration, Instant},
};
#[test]
fn audio_lock_inode_permissions_shared_and_exclusive() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("capture.sock");
    AudioLease::initialize(&socket).unwrap();
    let path = dir.path().join("audio.lock");
    let meta = std::fs::metadata(&path).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o660);
    AudioLease::initialize(&socket).unwrap();
    assert_eq!(std::fs::metadata(path).unwrap().ino(), meta.ino());
    let acquire = |exclusive| {
        AudioLease::acquire(
            &socket,
            exclusive,
            Instant::now() + Duration::from_millis(30),
            &|| true,
        )
        .unwrap()
    };
    let one = acquire(false).unwrap();
    let two = acquire(false).unwrap();
    assert!(acquire(true).is_none());
    drop(one);
    drop(two);
    let exclusive = acquire(true).unwrap();
    assert!(acquire(false).is_none());
    drop(exclusive);
    assert!(acquire(false).is_some());
}
#[test]
fn inherited_child_retains_exclusion_after_parent_lease_drop() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("capture.sock");
    AudioLease::initialize(&socket).unwrap();
    let lease = AudioLease::acquire(
        &socket,
        true,
        Instant::now() + Duration::from_millis(100),
        &|| true,
    )
    .unwrap()
    .unwrap();
    let mut command = Command::new("sleep");
    command
        .arg("0.3")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    lease.inherit(&mut command);
    let mut child = command.spawn().unwrap();
    drop(lease);
    assert!(AudioLease::acquire(
        &socket,
        false,
        Instant::now() + Duration::from_millis(50),
        &|| true
    )
    .unwrap()
    .is_none());
    child.wait().unwrap();
    assert!(AudioLease::acquire(
        &socket,
        false,
        Instant::now() + Duration::from_millis(50),
        &|| true
    )
    .unwrap()
    .is_some());
}
#[test]
fn symlink_and_revoked_lease_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("capture.sock");
    symlink("missing", dir.path().join("audio.lock")).unwrap();
    assert!(AudioLease::initialize(&socket).is_err());
    std::fs::remove_file(dir.path().join("audio.lock")).unwrap();
    AudioLease::initialize(&socket).unwrap();
    assert!(AudioLease::acquire(
        &socket,
        true,
        Instant::now() + Duration::from_millis(50),
        &|| false
    )
    .unwrap()
    .is_none());
}
#[test]
fn unix_peer_identity_is_kernel_resolved() {
    let (one, _two) = UnixStream::pair().unwrap();
    assert_eq!(peer_uid(&one).unwrap(), unsafe { libc::getuid() });
}
#[test]
fn ipc_client_bounds_and_generic_denials() {
    for reply in [
        b"{\"ok\":true}\n".to_vec(),
        b"{\"error\":\"denied\"}\n".to_vec(),
        b"{}".to_vec(),
        vec![b'x'; 262145],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("capture.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let valid = reply == b"{\"ok\":true}\n";
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream).read_line(&mut line).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&line).unwrap(),
                serde_json::json!({"action":"settings"})
            );
            let _ = stream.write_all(&reply);
        });
        assert_eq!(
            request(&path, &serde_json::json!({"action":"settings"})).is_ok(),
            valid
        );
        server.join().unwrap();
    }
}
#[test]
fn jpeg_validation_precedes_native_decoder_allocation() {
    let frame = [0xff, 0xd8, 0xff, 0xc0, 0, 8, 8, 0, 1, 0, 1, 1, 0xff, 0xd9];
    validate_jpeg(&frame).unwrap();
    for (index, value) in [(7, 255), (9, 255), (6, 16)] {
        let mut invalid = frame.to_vec();
        invalid[index] = value;
        assert!(validate_jpeg(&invalid).is_err());
    }
    assert!(validate_jpeg(&[0; 262145]).is_err());
    assert!(validate_jpeg(&[0xff, 0xd8, 0xff, 0xd9]).is_err());
}

#[test]
fn unix_global_deadlines_reject_slow_drip_and_blocked_writes() {
    use fambuddy_device::adapters::linux::unix::{read_line, write_all};
    let (mut reader, mut writer) = UnixStream::pair().unwrap();
    let drip = std::thread::spawn(move || {
        for _ in 0..12 {
            if writer.write_all(b"x").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    });
    let start = Instant::now();
    assert!(read_line(&mut reader, 100, start + Duration::from_millis(50)).is_err());
    assert!(start.elapsed() < Duration::from_millis(150));
    drop(reader);
    drip.join().unwrap();
    let (mut writer, _blocked_reader) = UnixStream::pair().unwrap();
    let start = Instant::now();
    assert!(write_all(
        &mut writer,
        &vec![0; 2 * 1024 * 1024],
        start + Duration::from_millis(50)
    )
    .is_err());
    assert!(start.elapsed() < Duration::from_millis(200));
}
#[test]
fn unix_line_framing_bounds_eof_and_expired_deadlines() {
    use fambuddy_device::adapters::linux::unix::{read_line, write_all};
    for (body, limit, valid) in [
        (b"{}\n  ".as_slice(), 20, true),
        (b"{}\nx".as_slice(), 20, false),
        (b"toolarge\n".as_slice(), 3, false),
        (b"".as_slice(), 20, false),
    ] {
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        writer.write_all(body).unwrap();
        drop(writer);
        assert_eq!(
            read_line(
                &mut reader,
                limit,
                Instant::now() + Duration::from_millis(50)
            )
            .is_ok(),
            valid
        );
    }
    let (mut stream, _peer) = UnixStream::pair().unwrap();
    assert!(read_line(&mut stream, 10, Instant::now() - Duration::from_secs(1)).is_err());
    assert!(write_all(&mut stream, b"x", Instant::now() - Duration::from_secs(1)).is_err());
}

#[test]
fn audio_parent_process_driver() {
    let Some(directory) = std::env::var_os("FAMBUDDY_TEST_AUDIO_PARENT") else {
        return;
    };
    let dir = std::path::PathBuf::from(directory);
    let socket = dir.join("capture.sock");
    AudioLease::initialize(&socket).unwrap();
    let lease = AudioLease::acquire(
        &socket,
        false,
        Instant::now() + Duration::from_millis(50),
        &|| true,
    )
    .unwrap()
    .unwrap();
    let mut command = Command::new("arecord");
    command
        .args([
            "-q", "-D", "null", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .stdin(Stdio::null());
    lease.inherit(&mut command);
    let mut child = command.spawn().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    assert!(child.try_wait().unwrap().is_none());
    std::fs::write(dir.join("pid"), child.id().to_string()).unwrap();
    std::process::exit(0);
}
#[test]
fn abrupt_audio_parent_exit_kills_native_arecord_and_releases_microphone_lease() {
    let dir = tempfile::tempdir().unwrap();
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "audio_parent_process_driver", "--nocapture"])
        .env("FAMBUDDY_TEST_AUDIO_PARENT", dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(result.success());
    let socket = dir.path().join("capture.sock");
    let lease = AudioLease::acquire(
        &socket,
        true,
        Instant::now() + Duration::from_secs(1),
        &|| true,
    )
    .unwrap();
    assert!(
        lease.is_some(),
        "An orphan arecord must not retain the microphone/audio lease"
    );
}
