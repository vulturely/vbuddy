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
    // An upgrade in progress holds the lock (or, without root, it cannot be taken):
    // either way the updater stops before it touches the network.
    let _held = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    )
    .upgrade_lock();
    for check_only in [true, false] {
        assert!(update(check_only).is_err());
        assert!(super::super::commands::NativeCommands::new()
            .and_then(|host| {
                crate::application::ports::commands::NativeCommandHost::update(&host, check_only)
            })
            .is_err());
    }
}
