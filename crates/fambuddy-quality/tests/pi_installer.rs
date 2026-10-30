//! Exercise the real bootstrap with native command doubles and real tar/SHA-256.
#![cfg(all(feature = "linux", target_os = "linux"))]
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
};
const ARCHIVE: &str = "vbuddy-raspberry-pi-aarch64.tar.gz";
static TOOLS: OnceLock<tempfile::TempDir> = OnceLock::new();
fn pack(payload: &Path, assets: &Path) {
    assert!(Command::new("tar")
        .arg("--dereference")
        .arg("-czf")
        .arg(assets.join(ARCHIVE))
        .arg("-C")
        .arg(payload)
        .arg(".")
        .status()
        .unwrap()
        .success());
    let sums = Command::new("sha256sum")
        .current_dir(assets)
        .arg(ARCHIVE)
        .output()
        .unwrap();
    assert!(sums.status.success());
    fs::write(assets.join("SHA256SUMS"), sums.stdout).unwrap();
}
fn tools() -> PathBuf {
    TOOLS
        .get_or_init(|| {
            let directory = tempfile::tempdir().unwrap();
            let output = Command::new("rustc")
                .args(["--edition=2021", "--cfg", "feature=\"linux\""])
                .arg(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("tests/fixtures/pi_install_tools.rs"),
                )
                .arg("-o")
                .arg(directory.path().join("tools"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            directory
        })
        .path()
        .join("tools")
}
struct Fixture {
    root: tempfile::TempDir,
    native: PathBuf,
    assets: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let payload = root.path().join("payload");
        let assets = root.path().join("assets");
        let native = root.path().join("native");
        for path in [
            payload.join("target/release"),
            payload.join("devices/fambuddy/linux/scripts/install"),
            assets.clone(),
            native.join("lib"),
            root.path().join("scratch"),
            root.path().join("bin"),
        ] {
            fs::create_dir_all(path).unwrap();
        }
        // Keep the shared executable inode unchanged while other tests archive it.
        // tar dereferences this symlink into a regular executable in the bundle.
        symlink(tools(), payload.join("target/release/fambuddy-device")).unwrap();
        fs::write(native.join("lib/libpiper.so"), b"reviewed fixture SDK").unwrap();
        fs::write(
            payload.join("devices/fambuddy/linux/scripts/install/bootstrap-system.sh"),
            "printf 'bootstrap\\n' >> \"$BUDDY_INSTALL_TEST_LOG\"\n",
        )
        .unwrap();
        let sums = Command::new("sha256sum")
            .current_dir(&payload)
            .args([
                "target/release/fambuddy-device",
                "devices/fambuddy/linux/scripts/install/bootstrap-system.sh",
            ])
            .output()
            .unwrap();
        assert!(sums.status.success());
        fs::write(payload.join("SHA256SUMS"), sums.stdout).unwrap();
        pack(&payload, &assets);
        for name in ["uname", "id", "getconf", "curl"] {
            symlink(tools(), root.path().join("bin").join(name)).unwrap();
        }
        Self {
            root,
            native,
            assets,
        }
    }
    fn command(&self, mode: &str, version: &str) -> Command {
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/install/install-raspberry-pi.sh");
        let mut command = Command::new("/bin/bash");
        command.args([
            "-c",
            "umask 077; exec \"$@\"",
            "installer-test",
            "/bin/bash",
        ]);
        command
            .arg(script)
            .arg(mode)
            .arg(version)
            .arg(&self.native)
            .args([
                "--address",
                "192.168.1.5",
                "--lan",
                "192.168.1.0/24",
                "--app-origin",
                "https://parent.example",
            ])
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.root.path().join("bin").display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("TMPDIR", self.root.path().join("scratch"))
            .env("BUDDY_TEST_ASSETS", &self.assets)
            .env("BUDDY_INSTALL_TEST_LOG", self.root.path().join("log"));
        command
    }
    fn log(&self) -> String {
        fs::read_to_string(self.root.path().join("log")).unwrap_or_default()
    }
    fn clean(&self) {
        assert_eq!(
            fs::read_dir(self.root.path().join("scratch"))
                .unwrap()
                .count(),
            0
        );
    }
}
fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
#[test]
fn verified_latest_install_delegates_models_and_identity_to_rust_and_cleans_staging() {
    let fixture = Fixture::new();
    success(fixture.command("install", "latest").output().unwrap());
    let log = fixture.log();
    assert!(log.contains("/latest/download/"));
    let actions: Vec<_> = log
        .lines()
        .filter(|line| line.starts_with("native ") || *line == "bootstrap")
        .map(|line| line.split('|').next().unwrap())
        .collect();
    assert_eq!(
        actions,
        [
            "bootstrap",
            "native voice-model",
            "native install-models",
            "native install-system"
        ]
    );
    assert!(log.contains("--app-origin|https://parent.example"));
    fixture.clean();
}
#[test]
fn pinned_upgrade_passes_native_binary_model_and_repo_paths_without_reprovisioning() {
    let fixture = Fixture::new();
    success(fixture.command("upgrade", "v0.2.0").output().unwrap());
    let log = fixture.log();
    assert!(log.contains("/download/v0.2.0/"));
    assert!(log.contains("native upgrade|--repo|"));
    assert!(log.contains("--device-binary|"));
    assert!(log.contains("--models|"));
    assert!(!log.contains("install-system"));
    fixture.clean();
}
#[test]
fn corrupted_or_failed_download_never_runs_bootstrap_or_native_installation() {
    for failed_download in [false, true] {
        let fixture = Fixture::new();
        if !failed_download {
            fs::write(
                fixture.assets.join("SHA256SUMS"),
                format!("{}  {ARCHIVE}\n", "0".repeat(64)),
            )
            .unwrap();
        }
        let mut command = fixture.command("install", "latest");
        if failed_download {
            command.env("BUDDY_TEST_DOWNLOAD_FAIL", "1");
        }
        assert!(!command.output().unwrap().status.success());
        assert!(!fixture.log().contains("bootstrap"));
        assert!(!fixture.log().contains("native "));
        fixture.clean();
    }
}
#[test]
fn internally_modified_archive_is_rejected_even_when_outer_checksum_is_valid() {
    let fixture = Fixture::new();
    let payload = fixture.root.path().join("payload");
    fs::write(
        payload.join("devices/fambuddy/linux/scripts/install/bootstrap-system.sh"),
        "exit 77\n",
    )
    .unwrap();
    pack(&payload, &fixture.assets);
    assert!(!fixture
        .command("install", "latest")
        .output()
        .unwrap()
        .status
        .success());
    assert!(!fixture.log().contains("bootstrap"));
    assert!(!fixture.log().contains("native "));
    fixture.clean();
}
#[test]
fn native_install_or_upgrade_failure_propagates_without_retry_and_cleans_staging() {
    for (mode, command) in [("install", "install-system"), ("upgrade", "upgrade")] {
        let fixture = Fixture::new();
        assert!(!fixture
            .command(mode, "latest")
            .env("BUDDY_TEST_NATIVE_FAIL", command)
            .output()
            .unwrap()
            .status
            .success());
        assert_eq!(
            fixture
                .log()
                .lines()
                .filter(|line| line.starts_with(&format!("native {command}|")))
                .count(),
            1
        );
        fixture.clean();
    }
}
#[test]
fn unsupported_platform_root_or_glibc_is_rejected_before_download() {
    for (name, value) in [
        ("BUDDY_TEST_ARCH", "x86_64"),
        ("BUDDY_TEST_UID", "1000"),
        ("BUDDY_TEST_GLIBC", "glibc 2.31"),
    ] {
        let fixture = Fixture::new();
        assert!(!fixture
            .command("install", "latest")
            .env(name, value)
            .output()
            .unwrap()
            .status
            .success());
        assert!(fixture.log().is_empty());
        fixture.clean();
    }
}
#[test]
fn invalid_mode_or_version_is_rejected_before_any_download() {
    for (mode, version) in [("destroy", "latest"), ("install", "../../other")] {
        let fixture = Fixture::new();
        assert!(!fixture
            .command(mode, version)
            .output()
            .unwrap()
            .status
            .success());
        assert!(fixture.log().is_empty());
        fixture.clean();
    }
}

#[test]
fn parallel_archives_leave_shared_executable_metadata_unchanged() {
    use std::os::unix::fs::MetadataExt;
    let binary = tools();
    let before = fs::metadata(&binary).unwrap();
    std::thread::scope(|scope| {
        let workers = (0..8)
            .map(|_| scope.spawn(Fixture::new))
            .collect::<Vec<_>>();
        let fixtures = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>();
        let after = fs::metadata(&binary).unwrap();
        assert_eq!(after.nlink(), 1);
        assert_eq!(
            (after.ctime(), after.ctime_nsec()),
            (before.ctime(), before.ctime_nsec())
        );
        // Archived executables must be regular files, independent of test tooling.
        let extracted = tempfile::tempdir().unwrap();
        assert!(Command::new("tar")
            .arg("-xzf")
            .arg(fixtures[0].assets.join(ARCHIVE))
            .arg("-C")
            .arg(extracted.path())
            .status()
            .unwrap()
            .success());
        let executable = extracted.path().join("target/release/fambuddy-device");
        assert!(fs::symlink_metadata(&executable).unwrap().is_file());
        assert_eq!(fs::read(executable).unwrap(), fs::read(binary).unwrap());
    });
}
