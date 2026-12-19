//! The one-command bootstrap (`scripts/install/fambuddy-pi.sh`) with recorded boards:
//! it refuses Pis and systems that cannot run FamBuddy with a clear message and exit
//! code, verifies a release, and hands everything else to the Rust installer.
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
        self.run_script(
            &repository().join("scripts/install/fambuddy-pi.sh"),
            args,
            &[],
        )
    }
    fn run_script(&self, script: &Path, args: &[&str], env: &[(&str, &str)]) -> Run {
        let path = format!(
            "{}:{}",
            self.path("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let output = Command::new("bash")
            .arg(script)
            .args(args)
            .env("PATH", path)
            .env("TMPDIR", self.path("tmp"))
            .env("FAMBUDDY_MODEL_FILE", self.path("model"))
            .envs(env.iter().copied())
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
        self.pack()
    }
    /// Archive `tree` into the local build and list the archive in the outer SHA256SUMS.
    fn pack(&self) -> PathBuf {
        let tree = self.path("tree");
        let build = self.path("build");
        fs::create_dir_all(&build).unwrap();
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
    /// Refused with `code` and `message`: no bootstrap, no Rust installer, no staging.
    fn untouched(&self, run: &Run, code: i32, message: &str) {
        assert_eq!(run.code, code, "{}", run.stderr);
        assert!(run.stderr.contains(message), "{message}: {}", run.stderr);
        assert!(!self.path("bootstrap").exists());
        assert!(!self.path("calls").exists());
        assert_eq!(fs::read_dir(self.path("tmp")).unwrap().count(), 0);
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

    // The Rust installer's failure is the script's failure, and staging still goes.
    let failed = sandbox.run_script(
        &repository().join("scripts/install/fambuddy-pi.sh"),
        &["--local", build.to_str().unwrap()],
        &[("FAKE_STATUS", "9")],
    );
    assert_eq!(failed.code, 9, "{}", failed.stderr);
    assert_eq!(fs::read_dir(sandbox.path("tmp")).unwrap().count(), 0);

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
fn a_release_missing_part_of_its_native_speech_bundle_never_reaches_bootstrap() {
    let sandbox = Sandbox::new(&PI5);
    let build = sandbox.release();
    let tree = sandbox.path("tree");
    let write = |asset: &str| {
        let path = tree.join(asset);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "native").unwrap();
    };
    // Libraries but no phonemizer data: Buddy could not speak, and the Pi must not
    // install apt packages or download models before that is caught.
    write("target/native/lib/libpiper.so");
    write("target/native/lib/libvosk.so");
    sandbox.pack();
    let run = sandbox.run(&["--local", build.to_str().unwrap()]);
    sandbox.untouched(&run, 7, "target/native/share/espeak-ng-data/phontab");

    // The complete bundle is handed on as usual.
    write("target/native/share/espeak-ng-data/phontab");
    sandbox.pack();
    let run = sandbox.run(&["--local", build.to_str().unwrap()]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(sandbox.path("bootstrap").is_file());
}

#[test]
fn a_sibling_role_is_passed_to_the_rust_installer_and_listed_in_the_help() {
    let sandbox = Sandbox::new(&PI5);
    let build = sandbox.release();
    let run = sandbox.run(&["--local", build.to_str().unwrap(), "--role", "sibling"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let calls = fs::read_to_string(sandbox.path("calls")).unwrap();
    let calls = calls.lines().collect::<Vec<_>>();
    assert_eq!(calls[..3], ["install-system", "--auto", "--repo"]);
    assert_eq!(calls[4..], ["--role", "sibling"]);
    assert!(sandbox.run(&["--help"]).stdout.contains("--role sibling"));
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

#[test]
fn an_archive_whose_files_do_not_match_its_own_checksums_is_refused() {
    let sandbox = Sandbox::new(&PI5);
    sandbox.release();
    // The outer checksum is recomputed, so only the inner SHA256SUMS catches this.
    executable(
        &sandbox.path("tree/devices/fambuddy/linux/scripts/install/bootstrap-system.sh"),
        "#!/bin/sh\nexit 77\n",
    );
    let build = sandbox.pack();
    let run = sandbox.run(&["--local", build.to_str().unwrap()]);
    sandbox.untouched(&run, 7, "unpacked release does not match its checksums");
}

#[test]
fn the_legacy_entry_point_runs_the_one_command_installer() {
    let sandbox = Sandbox::new(&PI5);
    let build = sandbox.release();
    let installer = sandbox.path("installer");
    fs::create_dir(&installer).unwrap();
    for name in ["install-raspberry-pi.sh", "fambuddy-pi.sh"] {
        fs::copy(
            repository().join("scripts/install").join(name),
            installer.join(name),
        )
        .unwrap();
    }
    let run = sandbox.run_script(
        &installer.join("install-raspberry-pi.sh"),
        &[
            "upgrade",
            build.to_str().unwrap(),
            "/old/native-bundle",
            "--redetect",
        ],
        &[],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stderr.contains("ignoring /old/native-bundle"));
    let calls = fs::read_to_string(sandbox.path("calls")).unwrap();
    let calls = calls.lines().collect::<Vec<_>>();
    assert_eq!(calls[..3], ["install-system", "--auto", "--repo"]);
    assert_eq!(calls[4..], ["--redetect"]);
}

/// Downloads signed by keys made for this run. The script copy differs from
/// fambuddy-pi.sh only in RELEASE_KEY, so the script itself trusts no other key.
#[cfg(target_os = "linux")]
mod signed {
    use super::*;
    use base64::Engine;
    use std::sync::OnceLock;

    const LATEST: &str = "v0.2.0";
    const RELEASES: &str = "https://github.com/vulturely/vbuddy/releases";
    static KEYS: OnceLock<tempfile::TempDir> = OnceLock::new();

    fn openssl(args: &[&str], paths: &[&Path]) -> Vec<u8> {
        let output = Command::new("openssl")
            .args(args)
            .args(paths)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
    fn key(name: &str) -> PathBuf {
        let keys = KEYS.get_or_init(|| {
            let keys = tempfile::tempdir().unwrap();
            for name in ["release", "other"] {
                openssl(
                    &["genpkey", "-algorithm", "ed25519", "-out"],
                    &[&keys.path().join(name)],
                );
            }
            keys
        });
        keys.path().join(name)
    }
    /// Ed25519 over "vbuddy-release <tag>\n" + SHA256SUMS, as releases are signed.
    fn sign(release: &Path, tag: &str, key: &Path) {
        let mut message = format!("vbuddy-release {tag}\n").into_bytes();
        message.extend(fs::read(release.join("SHA256SUMS")).unwrap());
        let input = release.join("signed-message");
        fs::write(&input, message).unwrap();
        openssl(
            &["pkeyutl", "-sign", "-rawin", "-inkey"],
            &[
                key,
                Path::new("-in"),
                &input,
                Path::new("-out"),
                &release.join("SHA256SUMS.sig"),
            ],
        );
    }
    /// A Pi 5 whose `curl` serves the given signed releases and logs every URL.
    fn sandbox(tags: &[&str]) -> Sandbox {
        let sandbox = Sandbox::new(&PI5);
        executable(
            &sandbox.path("bin/curl"),
            &format!(
                r#"#!/bin/sh
url= output= head=
while [ $# -gt 0 ]; do
  case $1 in
    https://*) url=$1 ;;
    --output) output=$2; shift ;;
    --head) head=1 ;;
  esac
  shift
done
echo "$url" >> '{log}'
if [ -n "$head" ]; then
  [ "$url" = {RELEASES}/latest ] || exit 98
  printf '%s' "{RELEASES}/tag/${{FAKE_LATEST:-{LATEST}}}"
  exit 0
fi
asset='{releases}'/${{url#{RELEASES}/download/}}
[ -f "$asset" ] || exit 22
cp "$asset" "$output"
"#,
                log = sandbox.path("downloads").display(),
                releases = sandbox.path("releases").display(),
            ),
        );
        let build = sandbox.release();
        for tag in tags {
            let release = sandbox.path("releases").join(tag);
            fs::create_dir_all(&release).unwrap();
            for asset in ["vbuddy-raspberry-pi-aarch64.tar.gz", "SHA256SUMS"] {
                fs::copy(build.join(asset), release.join(asset)).unwrap();
            }
            sign(&release, tag, &key("release"));
        }
        let der = openssl(
            &["pkey", "-pubout", "-outform", "DER", "-in"],
            &[&key("release")],
        );
        let public = base64::engine::general_purpose::STANDARD.encode(&der[der.len() - 32..]);
        let installer = sandbox.path("installer");
        fs::create_dir(&installer).unwrap();
        for name in ["fambuddy-pi.sh", "install-raspberry-pi.sh"] {
            let original =
                fs::read_to_string(repository().join("scripts/install").join(name)).unwrap();
            let copy = original
                .lines()
                .map(|line| match line.starts_with("readonly RELEASE_KEY=") {
                    true => format!("readonly RELEASE_KEY={public}"),
                    false => line.to_owned(),
                })
                .collect::<Vec<_>>()
                .join("\n")
                + "\n";
            let changed = original
                .lines()
                .zip(copy.lines())
                .filter(|(before, after)| before != after)
                .map(|(before, _)| before)
                .collect::<Vec<_>>();
            assert_eq!(original.lines().count(), copy.lines().count());
            assert_eq!(changed.len(), usize::from(name == "fambuddy-pi.sh"));
            assert!(changed
                .iter()
                .all(|line| line.starts_with("readonly RELEASE_KEY=")));
            fs::write(installer.join(name), copy).unwrap();
        }
        sandbox
    }
    fn install(sandbox: &Sandbox, args: &[&str], env: &[(&str, &str)]) -> Run {
        sandbox.run_script(&sandbox.path("installer/fambuddy-pi.sh"), args, env)
    }
    fn downloads(sandbox: &Sandbox) -> Vec<String> {
        fs::read_to_string(sandbox.path("downloads"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
    fn assets(tag: &str) -> Vec<String> {
        [
            "vbuddy-raspberry-pi-aarch64.tar.gz",
            "SHA256SUMS",
            "SHA256SUMS.sig",
        ]
        .map(|asset| format!("{RELEASES}/download/{tag}/{asset}"))
        .to_vec()
    }
    /// Bootstrap, then one `install-system --auto --repo <bundle>` with the options.
    fn installed(sandbox: &Sandbox, run: &Run) {
        assert_eq!(run.code, 0, "{}", run.stderr);
        assert!(sandbox.path("bootstrap").is_file());
        let calls = fs::read_to_string(sandbox.path("calls")).unwrap();
        let calls = calls.lines().collect::<Vec<_>>();
        assert_eq!(calls[..3], ["install-system", "--auto", "--repo"]);
        assert_eq!(calls[4..], ["--app-origin", "https://parent.example"]);
        assert_eq!(fs::read_dir(sandbox.path("tmp")).unwrap().count(), 0);
    }

    #[test]
    fn the_latest_release_is_resolved_once_verified_and_installed() {
        let sandbox = sandbox(&[LATEST]);
        let run = install(&sandbox, &["--app-origin", "https://parent.example"], &[]);
        installed(&sandbox, &run);
        let mut expected = vec![format!("{RELEASES}/latest")];
        expected.extend(assets(LATEST));
        assert_eq!(downloads(&sandbox), expected);
    }

    #[test]
    fn a_pinned_version_is_downloaded_without_looking_up_the_latest() {
        let sandbox = sandbox(&["v0.1.5"]);
        let run = install(
            &sandbox,
            &[
                "--version",
                "v0.1.5",
                "--app-origin",
                "https://parent.example",
            ],
            &[],
        );
        installed(&sandbox, &run);
        assert_eq!(downloads(&sandbox), assets("v0.1.5"));
    }

    #[test]
    fn the_legacy_entry_point_installs_the_latest_signed_release() {
        let sandbox = sandbox(&[LATEST]);
        let run = sandbox.run_script(
            &sandbox.path("installer/install-raspberry-pi.sh"),
            &[
                "install",
                "latest",
                "--app-origin",
                "https://parent.example",
            ],
            &[],
        );
        installed(&sandbox, &run);
        assert_eq!(downloads(&sandbox)[0], format!("{RELEASES}/latest"));
    }

    #[test]
    fn unsigned_or_wrongly_signed_releases_never_reach_the_installer() {
        for (case, message) in [
            ("missing", "Release v0.2.0 is not signed."),
            ("other tag", "not signed by the FamBuddy release key"),
            ("other key", "not signed by the FamBuddy release key"),
        ] {
            let sandbox = sandbox(&[LATEST]);
            let release = sandbox.path("releases").join(LATEST);
            match case {
                "missing" => fs::remove_file(release.join("SHA256SUMS.sig")).unwrap(),
                "other tag" => sign(&release, "v0.1.0", &key("release")),
                _ => sign(&release, LATEST, &key("other")),
            }
            sandbox.untouched(&install(&sandbox, &[], &[]), 7, message);
        }
    }

    #[test]
    fn a_failed_or_corrupted_download_never_reaches_the_installer() {
        let missing = sandbox(&[LATEST]);
        let run = install(&missing, &[], &[("FAKE_LATEST", "v9.9.9")]);
        missing.untouched(
            &run,
            7,
            "Cannot download vbuddy-raspberry-pi-aarch64.tar.gz",
        );

        let corrupted = sandbox(&[LATEST]);
        let release = corrupted.path("releases").join(LATEST);
        fs::write(
            release.join("SHA256SUMS"),
            format!("{}  vbuddy-raspberry-pi-aarch64.tar.gz\n", "0".repeat(64)),
        )
        .unwrap();
        sign(&release, LATEST, &key("release"));
        corrupted.untouched(
            &install(&corrupted, &[], &[]),
            7,
            "does not match its checksum",
        );
    }
}
