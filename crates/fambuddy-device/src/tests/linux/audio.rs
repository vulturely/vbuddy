use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[test]
fn live_audio_keeps_shared_lease_accepts_only_pcm_and_releases_after_reap() {
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    let program = executable(dir.path(), "live-player", "exec cat >/dev/null");
    let mut player = LivePlayer::default();
    assert!(player.play_program(&config, &[], &program).is_err());
    assert!(player.play_program(&config, &[0], &program).is_err());
    assert!(player
        .play_program(&config, &vec![0; 4098], &program)
        .is_err());
    player.play_program(&config, &[0; 640], &program).unwrap();
    player.play_program(&config, &[0; 640], &program).unwrap();
    assert!(AudioLease::acquire(
        &config.socket,
        true,
        Instant::now() + Duration::from_millis(30),
        &|| true
    )
    .unwrap()
    .is_none());
    player.stop();
    // Parallel forks may retain CLOEXEC descriptors until scheduled to exec.
    // Bound eventual cleanup without assuming a 30 ms scheduling quantum.
    assert!(AudioLease::acquire(
        &config.socket,
        true,
        Instant::now() + Duration::from_secs(1),
        &|| true
    )
    .unwrap()
    .is_some());
}
fn executable(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    // Keep executable writer descriptors out of the multithreaded test parent:
    // unrelated fork/exec children can otherwise inherit them temporarily.
    assert!(Command::new("sh")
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
fn playback_success_and_native_child_failure_are_distinct_and_cleanup_lease() {
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    let voice = executable(dir.path(), "voice", "cat >/dev/null; printf '\\000\\001'");
    let player = executable(dir.path(), "player", "cat >/dev/null");
    let programs = SpeechPrograms {
        voice: voice.clone(),
        player: player.clone(),
    };
    let started = AtomicBool::new(false);
    assert!(synthesize(
        &config,
        "approved answer",
        Instant::now() + Duration::from_secs(2),
        &|| true,
        &|| {
            started.store(true, Ordering::Release);
        },
        &programs
    )
    .unwrap());
    assert!(started.load(Ordering::Acquire));
    let failed = executable(dir.path(), "failed", "cat >/dev/null; exit 1");
    for programs in [
        SpeechPrograms {
            voice: failed.clone(),
            player: player.clone(),
        },
        SpeechPrograms {
            voice: voice.clone(),
            player: failed,
        },
    ] {
        assert!(!synthesize(
            &config,
            "approved",
            Instant::now() + Duration::from_secs(2),
            &|| true,
            &|| {},
            &programs
        )
        .unwrap());
    }
    assert!(AudioLease::acquire(
        &config.socket,
        false,
        Instant::now() + Duration::from_secs(1),
        &|| true
    )
    .unwrap()
    .is_some());
}
#[test]
fn revocation_busy_audio_and_spawn_failures_do_not_leak_children_or_authority() {
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    let voice = executable(dir.path(), "voice", "cat >/dev/null; exec sleep 10");
    let player = executable(dir.path(), "player", "exec cat >/dev/null");
    let programs = SpeechPrograms { voice, player };
    let calls = AtomicUsize::new(0);
    let before = Instant::now();
    assert!(!synthesize(
        &config,
        "approved",
        Instant::now() + Duration::from_secs(2),
        &|| calls.fetch_add(1, Ordering::AcqRel) < 5,
        &|| {},
        &programs
    )
    .unwrap());
    assert!(before.elapsed() < Duration::from_secs(1));
    let shared = AudioLease::acquire(
        &config.socket,
        false,
        Instant::now() + Duration::from_millis(50),
        &|| true,
    )
    .unwrap()
    .unwrap();
    assert!(!synthesize(
        &config,
        "paired",
        Instant::now() + Duration::from_millis(30),
        &|| true,
        &|| {},
        &programs
    )
    .unwrap());
    drop(shared);
    assert!(!synthesize(
        &config,
        "unapproved",
        Instant::now() + Duration::from_secs(1),
        &|| false,
        &|| panic!("Must not start"),
        &programs
    )
    .unwrap());
    let missing = SpeechPrograms {
        voice: dir.path().join("missing"),
        player: programs.player,
    };
    assert!(synthesize(
        &config,
        "approved",
        Instant::now() + Duration::from_secs(1),
        &|| true,
        &|| {},
        &missing
    )
    .is_err());
    assert!(AudioLease::acquire(
        &config.socket,
        false,
        Instant::now() + Duration::from_secs(1),
        &|| true
    )
    .unwrap()
    .is_some());
}

#[test]
fn reaper_kills_a_sigterm_ignoring_native_child_and_invalid_runtime_inodes_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let program = executable(
        dir.path(),
        "ignores-term",
        &format!("trap '' TERM; : > '{}'; exec sleep 10", ready.display()),
    );
    let mut child = Command::new(program).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    while !ready.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ready.exists());
    let before = Instant::now();
    reap(&mut child).unwrap();
    assert!(before.elapsed() < Duration::from_secs(1));
    assert!(child.try_wait().unwrap().is_some());
    reap(&mut child).unwrap();
    let socket = dir.path().join("capture.sock");
    std::fs::create_dir(dir.path().join("audio.lock")).unwrap();
    assert!(AudioLease::initialize(&socket).is_err());
    assert!(AudioLease::acquire(
        &socket,
        false,
        Instant::now() + Duration::from_millis(20),
        &|| true
    )
    .is_err());
    assert!(AudioLease::initialize(Path::new("/")).is_err());
    assert!(!speak(
        &Configuration::default(),
        "unapproved",
        Instant::now() + Duration::from_secs(1),
        &|| false,
        &|| panic!("Unauthorized speech started")
    )
    .unwrap());
}

#[test]
fn bounded_text_and_partial_process_startup_never_render_without_a_player() {
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    let voice = executable(
        dir.path(),
        "long-running-voice",
        "cat >/dev/null; exec sleep 10",
    );
    let player = executable(dir.path(), "early-success-player", "exit 0");
    let programs = SpeechPrograms { voice, player };
    for text in [String::new(), "x".repeat(8001)] {
        assert!(!synthesize(
            &config,
            &text,
            Instant::now() + Duration::from_secs(1),
            &|| true,
            &|| panic!("Invalid text rendered"),
            &programs
        )
        .unwrap());
    }
    assert!(!synthesize(
        &config,
        "approved",
        Instant::now() + Duration::from_millis(100),
        &|| true,
        &|| {},
        &programs
    )
    .unwrap());
    let failed = SpeechPrograms {
        voice: programs.voice,
        player: dir.path().join("missing-player"),
    };
    assert!(synthesize(
        &config,
        "approved",
        Instant::now() + Duration::from_secs(1),
        &|| true,
        &|| panic!("Partial startup must not render"),
        &failed
    )
    .is_err());
    assert!(AudioLease::acquire(
        &config.socket,
        false,
        Instant::now() + Duration::from_secs(1),
        &|| true
    )
    .unwrap()
    .is_some());
}
#[test]
fn live_player_refuses_exclusive_audio_and_restarts_after_a_native_player_exits() {
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    let program = executable(dir.path(), "short-player", "exit 0");
    let mut player = LivePlayer::default();
    let exclusive = AudioLease::acquire(
        &config.socket,
        true,
        Instant::now() + Duration::from_millis(50),
        &|| true,
    )
    .unwrap()
    .unwrap();
    assert!(player.play_program(&config, &[0; 640], &program).is_err());
    drop(exclusive);
    let _ = player.play_program(&config, &[0; 640], &program);
    let first = player.child.as_ref().unwrap().id();
    std::thread::sleep(Duration::from_millis(20));
    let _ = player.play_program(&config, &[0; 640], &program);
    assert_ne!(player.child.as_ref().unwrap().id(), first);
    player.stop();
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
fn missing_runtime_resources_and_a_live_player_losing_stdin_fail_without_retaining_exclusion() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("capture.sock");
    assert!(AudioLease::initialize(&dir.path().join("missing/capture.sock")).is_err());
    assert!(AudioLease::acquire(
        Path::new("/"),
        true,
        Instant::now() + Duration::from_millis(20),
        &|| true
    )
    .is_err());
    let config = Configuration {
        socket: socket.clone(),
        ..Configuration::default()
    };
    let absent = SpeechPrograms {
        voice: dir.path().join("absent-voice"),
        player: dir.path().join("absent-player"),
    };
    assert!(synthesize(
        &config,
        "approved",
        Instant::now() + Duration::from_secs(1),
        &|| true,
        &|| {},
        &absent
    )
    .is_err());
    AudioLease::initialize(&socket).unwrap();
    let mut player = LivePlayer::default();
    assert!(player
        .play_program(&config, &[0; 640], &dir.path().join("missing-player"))
        .is_err());
    let program = dir.path().join("closed-stdin");
    assert!(Command::new("rustc")
        .args(["--edition=2021", "--cfg", "feature=\"linux\""])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/closed_stdin.rs"
        ))
        .arg("-o")
        .arg(&program)
        .status()
        .unwrap()
        .success());
    let ready = program.with_extension("ready");
    let _ = player.play_program(&config, &[0; 640], &program);
    let deadline = Instant::now() + Duration::from_secs(1);
    while !ready.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ready.exists());
    // A child that another test thread forks but has not yet exec'd briefly holds a copy
    // of the pipe's read end, so a write can still land. Twenty writes stay well under
    // the pipe buffer, so the error is the closed reader, not a full pipe.
    let mut failed = false;
    for _ in 0..20 {
        if player.play_program(&config, &[0; 640], &program).is_err() {
            failed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(failed);
    player.stop();
    assert!(AudioLease::acquire(
        &socket,
        true,
        Instant::now() + Duration::from_secs(1),
        &|| true
    )
    .unwrap()
    .is_some());
}
#[test]
fn a_stalled_native_pipeline_is_cancelled_at_its_deadline_and_both_children_are_reaped() {
    let dir = tempfile::tempdir().unwrap();
    let config = Configuration {
        socket: dir.path().join("capture.sock"),
        ..Configuration::default()
    };
    AudioLease::initialize(&config.socket).unwrap();
    let programs = SpeechPrograms {
        voice: executable(dir.path(), "stalled-voice", "cat >/dev/null; exec sleep 10"),
        player: executable(dir.path(), "stalled-player", "exec cat >/dev/null"),
    };
    let before = Instant::now();
    assert!(!synthesize(
        &config,
        "approved",
        Instant::now() + Duration::from_millis(100),
        &|| true,
        &|| {},
        &programs
    )
    .unwrap());
    assert!(before.elapsed() < Duration::from_secs(1));
    assert!(AudioLease::acquire(
        &config.socket,
        true,
        Instant::now() + Duration::from_secs(1),
        &|| true
    )
    .unwrap()
    .is_some());
}
