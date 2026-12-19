use super::*;
#[test]
fn upgrade_signals_cancel_command_and_permit_rollback_commands() {
    if std::env::var_os("FAMBUDDY_TEST_UPGRADE_SIGNAL").is_none() {
        let mut child=Command::new(std::env::current_exe().unwrap()).args(["--exact","adapters::linux::provision::tests::upgrade_signals_cancel_command_and_permit_rollback_commands"]).env("FAMBUDDY_TEST_UPGRADE_SIGNAL","1").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("Interrupted upgrade command did not stop");
            }
            thread::sleep(Duration::from_millis(10));
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let _guard = UpgradeInterruptGuard::install().unwrap();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            unsafe {
                libc::kill(libc::getpid(), signal);
            }
        });
        let start = Instant::now();
        assert!(LinuxDeploymentHost
            .run(&CommandSpec::new("sh").arg("-c").arg("sleep 60"))
            .is_err());
        sender.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(
            LinuxDeploymentHost
                .run(&CommandSpec::new("true"))
                .unwrap()
                .success
        );
        interrupted(signal);
        assert!(LinuxDeploymentHost.run(&CommandSpec::new("true")).is_err());
        assert!(
            LinuxDeploymentHost
                .run(&CommandSpec::new("true"))
                .unwrap()
                .success
        );
    }
    // An interruption that arrives after the command exited, while a detached
    // descendant still holds its output open, still fails the step: the upgrade
    // restores instead of acting on the result. The command exits only once its
    // descendant is in its own session, out of reach of the command's process group.
    let directory = tempfile::tempdir().unwrap();
    let ready = directory.path().join("ready");
    let fifo = std::ffi::CString::new(ready.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let sender = thread::spawn(|| {
        thread::sleep(Duration::from_millis(300));
        interrupted(libc::SIGTERM);
    });
    let error = LinuxDeploymentHost
        .run(
            &CommandSpec::new("sh")
                .arg("-c")
                .arg(r#"setsid sh -c 'echo > "$0"; exec sleep 2' "$1" & read _ < "$1""#)
                .arg("sh")
                .arg(ready.to_str().unwrap()),
        )
        .unwrap_err();
    sender.join().unwrap();
    assert!(error.to_string().contains("interrupted"), "{error}");
    assert!(
        LinuxDeploymentHost
            .run(&CommandSpec::new("true"))
            .unwrap()
            .success
    );
}

#[test]
fn installer_network_choice_uses_controlling_terminal_with_piped_stdin() {
    use std::os::fd::FromRawFd;
    const MARKER: &str = "FAMBUDDY_TEST_NETWORK_TERMINAL";
    let choices = vec!["Ethernet".into(), "Wi-Fi".into()];
    if let Some(mode) = std::env::var_os(MARKER) {
        let selected = LinuxDeploymentHost.choose_network(&choices);
        if mode == "tty" {
            assert_eq!(selected.unwrap(), 1);
        } else {
            assert!(selected.unwrap_err().to_string().contains("--interface"));
        }
        return;
    }
    for mode in ["tty", "headless"] {
        let mut master = -1;
        let mut slave = -1;
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                )
            },
            0
        );
        let mut terminal = unsafe { File::from_raw_fd(master) };
        let _device = unsafe { File::from_raw_fd(slave) };
        unsafe {
            assert_ne!(libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC), -1);
            assert_ne!(libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC), -1);
        }
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "adapters::linux::provision::tests::installer_network_choice_uses_controlling_terminal_with_piped_stdin"])
            .env(MARKER, mode).stdout(Stdio::piped()).stderr(Stdio::piped());
        command.stdin(Stdio::piped());
        unsafe {
            command.pre_exec(move || {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                if mode == "tty" && libc::ioctl(slave, libc::TIOCSCTTY, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        if mode == "tty" {
            terminal.write_all(b"2\n").unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("Network selection did not finish");
            }
            thread::sleep(Duration::from_millis(10));
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn updater_waits_end_on_interruption_and_a_held_upgrade_lock_stops_it_before_any_download() {
    use crate::application::ports::update::UpdateHost;
    INTERRUPTED.store(false, std::sync::atomic::Ordering::Release);
    LinuxDeploymentHost.pause(Duration::from_millis(5)).unwrap();
    interrupted(libc::SIGTERM);
    assert!(LinuxDeploymentHost.pause(Duration::from_secs(60)).is_err());
    INTERRUPTED.store(false, std::sync::atomic::Ordering::Release);
    // An upgrade in progress holds the lock, and the updater skips without failing (or,
    // without root, the lock cannot be taken): either way it stops before it touches the
    // network.
    let held = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    )
    .upgrade_lock();
    for check_only in [true, false] {
        let result = update(check_only);
        assert!(matches!(result, Ok(None)) && held.is_ok() || result.is_err() && held.is_err());
        let output = super::super::commands::NativeCommands::new().and_then(|host| {
            crate::application::ports::commands::NativeCommandHost::update(&host, check_only)
        });
        match output {
            Ok(output) => assert!(held.is_ok() && output["skipped"].is_string()),
            Err(_) => assert!(held.is_err()),
        }
    }
}

#[test]
fn the_updater_skips_while_another_install_holds_the_lock_and_fails_when_it_cannot_lock() {
    // The updater installs interruption handlers, so it runs in a child copy of this
    // test, away from the other tests' signals.
    const MARKER: &str = "FAMBUDDY_TEST_UPDATE_LOCK";
    if std::env::var_os(MARKER).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "adapters::linux::provision::tests::the_updater_skips_while_another_install_holds_the_lock_and_fails_when_it_cannot_lock",
                "--nocapture",
            ])
            .env(MARKER, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let installation = |lock: std::path::PathBuf| {
        crate::repositories::installation::InstallationRepository::new(InstallationPaths {
            lock,
            ..InstallationPaths::default()
        })
    };
    let repository = installation(directory.path().join("upgrade.lock"));
    let held = upgrade_lock_unless_held(&repository).unwrap();
    assert!(held.is_some());
    // An install or another update has it: skip, so the timer checks again later,
    // before anything is checked or downloaded.
    assert!(upgrade_lock_unless_held(&repository).unwrap().is_none());
    for check_only in [true, false] {
        assert!(update_installation(&repository, check_only)
            .unwrap()
            .is_none());
    }
    drop(held);
    assert!(upgrade_lock_unless_held(&repository).unwrap().is_some());
    // A lock that cannot be taken at all is an error, not a skip.
    let missing = installation(directory.path().join("missing/upgrade.lock"));
    assert!(upgrade_lock_unless_held(&missing).is_err());
    assert!(update_installation(&missing, true).is_err());
}
