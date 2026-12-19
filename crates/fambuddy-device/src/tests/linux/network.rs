use super::*;
use std::os::unix::fs::PermissionsExt;

/// Runs `action`, retrying only while Linux calls the stub "Text file busy".
///
/// `execve` fails with `ETXTBSY` while any process holds a write handle to the file.
/// Writing a stub opens one, and a `Command::spawn` on another test thread can fork
/// inside that window: the fork inherits the handle and drops it only when it execs,
/// so a stub run fails although the stub is complete. The kernel clears it within
/// microseconds. Every other outcome, including a refusal a test is asserting, is
/// returned untouched.
fn settled<T>(action: impl Fn() -> crate::Result<T>) -> crate::Result<T> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let result = action();
        if !busy(&result) || Instant::now() >= deadline {
            return result;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn busy<T>(result: &crate::Result<T>) -> bool {
    result.as_ref().err().is_some_and(|error| {
        error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::ExecutableFileBusy)
    })
}

fn fake(dir: &std::path::Path, script: &str) -> Nmcli {
    let program = dir.join("nmcli");
    std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    Nmcli { program }
}

#[test]
fn parses_escaped_fields_connectivity_and_nearby_networks() {
    assert_eq!(fields(r"yes:My\:Net\\work"), ["yes", r"My:Net\work"]);
    assert_eq!(internet("full\n"), Internet::Full);
    assert_eq!(internet("portal"), Internet::Limited);
    assert_eq!(internet("limited"), Internet::Limited);
    assert_eq!(internet("none"), Internet::None);
    assert_eq!(internet("unknown"), Internet::Unknown);
    let report = "*:Home:78:WPA2 WPA3\n :Home:40:WPA2\n :Cafe:90:\n :Guest:55:--\n :Bad:x:\n :-flag:60:WPA2\n ::70:WPA2\nbroken\n :Loud:101:WPA2\n";
    let found = networks(report);
    assert_eq!(
        found,
        vec![
            WifiNetwork {
                ssid: "Home".into(),
                signal: 78,
                secure: true,
                active: true
            },
            WifiNetwork {
                ssid: "Cafe".into(),
                signal: 90,
                secure: false,
                active: false
            },
            WifiNetwork {
                ssid: "Guest".into(),
                signal: 55,
                secure: false,
                active: false
            },
        ]
    );
    let many: String = (0..30).map(|i| format!(" :Net{i}:{i}:WPA2\n")).collect();
    assert_eq!(networks(&many).len(), MAX_NETWORKS);
    assert_eq!(networks(&many)[0].ssid, "Net29");
}

#[test]
fn reads_status_scans_and_joins_without_putting_the_password_in_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let script = format!(
        r#"echo "$@" >> {log}
case "$*" in
  *CONNECTIVITY*) echo full ;;
  *ACTIVE,SSID*) printf 'no:Other\nyes:Home\n' ;;
  *IN-USE*) printf '*:Home:80:WPA2\n' ;;
  *connect*) cat >> {log}.stdin ;;
esac"#,
        log = log.display()
    );
    let nmcli = fake(dir.path(), &script);
    assert_eq!(
        settled(|| nmcli.status()).unwrap(),
        NetworkStatus {
            ssid: "Home".into(),
            internet: Internet::Full
        }
    );
    assert_eq!(settled(|| nmcli.scan()).unwrap()[0].ssid, "Home");
    settled(|| nmcli.join("Home", Some("correct horse"))).unwrap();
    settled(|| nmcli.join("Cafe", None)).unwrap();
    assert!(settled(|| nmcli.join("-bad", Some("password"))).is_err());
    let arguments = std::fs::read_to_string(&log).unwrap();
    assert!(arguments.contains("--wait 30 --ask device wifi connect Home"));
    assert!(arguments.contains("device wifi connect Cafe"));
    assert!(!arguments.contains("correct horse"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("log.stdin")).unwrap(),
        "correct horse\n"
    );
}

#[test]
fn refusals_missing_programs_and_hangs_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let refused = fake(dir.path(), "exit 4");
    assert!(settled(|| refused.status()).is_err());
    assert!(Nmcli {
        program: dir.path().join("absent")
    }
    .scan()
    .is_err());
    let slow = fake(dir.path(), "sleep 60");
    let started = Instant::now();
    assert!(settled(|| slow.run(&["x"], None, Duration::from_millis(200))).is_err());
    assert!(started.elapsed() < Duration::from_secs(5));
    let empty = fake(dir.path(), "true");
    assert_eq!(
        settled(|| empty.status()).unwrap(),
        NetworkStatus {
            ssid: String::new(),
            internet: Internet::Unknown
        }
    );
    assert_eq!(Nmcli::default().program, PathBuf::from("nmcli"));
}

#[test]
fn a_network_name_the_screen_refuses_is_shown_as_none() {
    let dir = tempfile::tempdir().unwrap();
    let odd = fake(
        dir.path(),
        r#"case "$*" in *CONNECTIVITY*) echo full ;; *) echo 'yes:-Home' ;; esac"#,
    );
    // The snapshot would not decode with this name, and the screen would go offline.
    assert_eq!(
        settled(|| odd.status()).unwrap(),
        NetworkStatus {
            ssid: String::new(),
            internet: Internet::Full
        }
    );
}
