//! The one-command bootstrap (`scripts/install/fambuddy-pi.sh`) with recorded boards:
//! it refuses Pis and systems that cannot run FamBuddy with a clear message and exit
//! code, verifies a release, and hands everything else to the Rust installer.
#![cfg(unix)]
use sha2::Digest;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn executable(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
/// A Pi as the script sees it: `uname`, `getconf`, `id`, `df` and the board model.
struct Pi {
    machine: &'static str,
    kernel: &'static str,
    bits: &'static str,
    libc: &'static str,
    uid: &'static str,
    free_mib: &'static str,
    model: &'static str,
}
const PI5: Pi = Pi {
    machine: "aarch64",
    kernel: "Linux",
    bits: "64",
    libc: "glibc 2.36",
    uid: "0",
    free_mib: "20000",
    model: "Raspberry Pi 5 Model B Rev 1.0",
};
struct Run {
    code: i32,
    stderr: String,
    stdout: String,
}
struct Sandbox {
    temp: tempfile::TempDir,
}
impl Sandbox {
    fn new(pi: &Pi) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("bin");
        let Pi {
            machine,
            kernel,
            bits,
            libc,
            uid,
            free_mib,
            model,
        } = pi;
        executable(
            &bin.join("uname"),
            &format!("#!/bin/sh\ncase \"$1\" in -s) echo {kernel} ;; -m) echo {machine} ;; esac\n"),
        );
        executable(
            &bin.join("getconf"),
            &format!("#!/bin/sh\ncase \"$1\" in LONG_BIT) echo {bits} ;; GNU_LIBC_VERSION) echo '{libc}' ;; esac\n"),
        );
        executable(&bin.join("id"), &format!("#!/bin/sh\necho {uid}\n"));
        executable(
            &bin.join("df"),
            &format!("#!/bin/sh\necho 'Filesystem 1048576-blocks Used Available Capacity Mounted'\necho \"/dev/root 30000 1000 {free_mib} 5% /\"\n"),
        );
        executable(
            &bin.join("curl"),
            "#!/bin/sh\necho 'unexpected network access' >&2\nexit 99\n",
        );
        let gnu = Command::new("sha256sum")
            .arg("--version")
            .output()
            .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains("GNU"));
        if !gnu {
            executable(
                &bin.join("sha256sum"),
                "#!/bin/sh\nexec shasum -a 256 \"$@\"\n",
            );
        }
        let mut model_bytes = model.as_bytes().to_vec();
        model_bytes.push(0);
        fs::write(temp.path().join("model"), model_bytes).unwrap();
        fs::create_dir(temp.path().join("tmp")).unwrap();
        Self { temp }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.temp.path().join(name)
    }
    fn run(&self, args: &[&str]) -> Run {
        let path = format!(
            "{}:{}",
            self.path("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let output = Command::new("bash")
            .arg(repository().join("scripts/install/fambuddy-pi.sh"))
            .args(args)
            .env("PATH", path)
            .env("TMPDIR", self.path("tmp"))
            .env("FAMBUDDY_MODEL_FILE", self.path("model"))
            .output()
            .unwrap();
        Run {
            code: output.status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        }
    }
    /// A local build: the archive, its outer SHA256SUMS (with the installer script, as
    /// releases list it) and a recording Rust installer.
    fn release(&self) -> PathBuf {
        let tree = self.path("tree");
        let calls = self.path("calls");
        executable(
            &tree.join("target/release/fambuddy-device"),
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit ${{FAKE_STATUS:-0}}\n",
                calls.display()
            ),
        );
        executable(&tree.join("target/release/fambuddy-hub"), "#!/bin/sh\n");
        executable(
            &tree.join("devices/fambuddy/linux/scripts/install/bootstrap-system.sh"),
            &format!(
                "#!/bin/sh\necho bootstrapped > '{}'\n",
                self.path("bootstrap").display()
            ),
        );
        fs::write(tree.join("VERSION"), "v0.2.0\n").unwrap();
        let mut sums = String::new();
        for file in [
            "VERSION",
            "devices/fambuddy/linux/scripts/install/bootstrap-system.sh",
            "target/release/fambuddy-device",
            "target/release/fambuddy-hub",
        ] {
            let digest = sha2::Sha256::digest(fs::read(tree.join(file)).unwrap());
            sums.push_str(&format!("{digest:x}  ./{file}\n"));
        }
        fs::write(tree.join("SHA256SUMS"), sums).unwrap();
        let build = self.path("build");
        fs::create_dir(&build).unwrap();
        let archive = build.join("vbuddy-raspberry-pi-aarch64.tar.gz");
        assert!(Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&tree)
            .arg(".")
            .status()
            .unwrap()
            .success());
        let digest = sha2::Sha256::digest(fs::read(&archive).unwrap());
        fs::write(
            build.join("SHA256SUMS"),
            format!(
                "{digest:x}  vbuddy-raspberry-pi-aarch64.tar.gz\n{}  fambuddy-pi.sh\n",
                "0".repeat(64)
            ),
        )
        .unwrap();
        build
    }
}

#[test]
fn boards_and_systems_that_cannot_run_fambuddy_are_refused_with_a_reason() {
    let cases = [
        (
            Pi {
                machine: "armv7l",
                bits: "32",
                model: "Raspberry Pi 4 Model B Rev 1.4",
                ..PI5
            },
            3,
            "Reinstall Raspberry Pi OS (64-bit)",
        ),
        (
            // 32-bit Raspberry Pi OS on a Pi 5 boots a 64-bit kernel.
            Pi { bits: "32", ..PI5 },
            3,
            "Reinstall Raspberry Pi OS (64-bit)",
        ),
        (
            Pi {
                machine: "armv7l",
                bits: "32",
                model: "Raspberry Pi 2 Model B Rev 1.2",
                ..PI5
            },
            3,
            "Reinstall Raspberry Pi OS (64-bit)",
        ),
        (
            Pi {
                machine: "armv7l",
                bits: "32",
                model: "Raspberry Pi 2 Model B Rev 1.1",
                ..PI5
            },
            3,
            "cannot run FamBuddy: its processor is 32-bit only",
        ),
        (
            Pi {
                machine: "armv6l",
                bits: "32",
                model: "Raspberry Pi Zero W Rev 1.1",
                ..PI5
            },
            3,
            "cannot run FamBuddy: its processor is 32-bit only",
        ),
        (
            Pi {
                machine: "armv6l",
                bits: "32",
                model: "Raspberry Pi Model B Plus Rev 1.2",
                ..PI5
            },
            3,
            "32-bit only",
        ),
        (
            Pi {
                machine: "x86_64",
                model: "",
                ..PI5
            },
            3,
            "needs 64-bit ARM Linux (aarch64); this machine is x86_64",
        ),
        (
            Pi {
                kernel: "Darwin",
                ..PI5
            },
            3,
            "installs on Raspberry Pi OS (Linux) only",
        ),
        (
            Pi {
                libc: "glibc 2.31",
                ..PI5
            },
            4,
            "Bookworm or newer (glibc 2.36+; this system has glibc 2.31)",
        ),
        (Pi { uid: "1000", ..PI5 }, 5, "| sudo bash"),
        (
            Pi {
                free_mib: "300",
                ..PI5
            },
            6,
            "Only 300 MB free",
        ),
    ];
    for (pi, code, message) in cases {
        let sandbox = Sandbox::new(&pi);
        let run = sandbox.run(&[]);
        assert_eq!(run.code, code, "{message}: {}", run.stderr);
        assert!(run.stderr.contains(message), "{message}: {}", run.stderr);
    }
    let sandbox = Sandbox::new(&PI5);
    for args in [
        &["--version", "latest-ish"][..],
        &["--version"],
        &["--local", "/missing"],
    ] {
        assert_eq!(sandbox.run(args).code, 2, "{args:?}");
    }
    let help = sandbox.run(&["--help"]);
    assert_eq!(help.code, 0);
    assert!(help.stdout.contains("--redetect"));
}

#[test]
fn a_verified_local_build_is_handed_to_the_rust_installer_with_every_option() {
    let sandbox = Sandbox::new(&Pi {
        model: "Raspberry Pi Zero 2 W Rev 1.0",
        ..PI5
    });
    let build = sandbox.release();
    let run = sandbox.run(&[
        "--local",
        build.to_str().unwrap(),
        "--app-origin",
        "https://parent.example",
        "--no-screen",
    ]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.contains("checked SHA-256 only"),
        "{}",
        run.stdout
    );
    assert!(sandbox.path("bootstrap").is_file());
    let calls = fs::read_to_string(sandbox.path("calls")).unwrap();
    let calls = calls.lines().collect::<Vec<_>>();
    assert_eq!(calls[..3], ["install-system", "--auto", "--repo"]);
    assert!(calls[3].ends_with("/bundle"));
    assert_eq!(
        calls[4..],
        ["--app-origin", "https://parent.example", "--no-screen"]
    );
    // The staging directory is removed afterwards.
    assert_eq!(fs::read_dir(sandbox.path("tmp")).unwrap().count(), 0);

    // The Rust installer's failure is the script's failure.
    let failed = Command::new("bash")
        .arg(repository().join("scripts/install/fambuddy-pi.sh"))
        .args(["--local", build.to_str().unwrap()])
        .env(
            "PATH",
            format!(
                "{}:{}",
                sandbox.path("bin").display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .env("TMPDIR", sandbox.path("tmp"))
        .env("FAMBUDDY_MODEL_FILE", sandbox.path("model"))
        .env("FAKE_STATUS", "9")
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(9));

    // A tampered archive never reaches the installer.
    fs::remove_file(sandbox.path("calls")).unwrap();
    let archive = build.join("vbuddy-raspberry-pi-aarch64.tar.gz");
    let mut bytes = fs::read(&archive).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(&archive, bytes).unwrap();
    let run = sandbox.run(&["--local", build.to_str().unwrap()]);
    assert_eq!(run.code, 7, "{}", run.stderr);
    assert!(run.stderr.contains("does not match its checksum"));
    assert!(!sandbox.path("calls").exists());
}

#[test]
fn the_installer_trusts_the_same_release_key_as_the_device() {
    let script = fs::read_to_string(repository().join("scripts/install/fambuddy-pi.sh")).unwrap();
    let key = script
        .lines()
        .find_map(|line| line.strip_prefix("readonly RELEASE_KEY="))
        .unwrap();
    assert_eq!(key, fambuddy_device::domain::update::RELEASE_PUBLIC_KEY);
}
