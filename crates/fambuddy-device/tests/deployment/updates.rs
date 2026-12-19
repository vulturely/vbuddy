//! The signed updater against the upgrade fakes: verification, policy, idle waiting,
//! install and rollback.
use super::*;
use base64::Engine;
use fambuddy_device::{
    application::{
        ports::update::UpdateRepository,
        services::deployment::update::{Patience, Updater},
    },
    domain::update::*,
    repositories::update::FileUpdateRepository,
};
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::Digest;

const API: &str = "https://api.github.com/repos/vulturely/vbuddy/releases/latest";
const ARCHIVE_BYTES: &[u8] = b"signed release archive";

struct Release {
    f: Fixture,
    updates: FileUpdateRepository,
    key: String,
    pair: Ed25519KeyPair,
    root: PathBuf,
}
fn url(tag: &str, name: &str) -> String {
    format!("https://github.com/vulturely/vbuddy/releases/download/{tag}/{name}")
}
impl Release {
    fn updater(&self, attempts: u32) -> Updater<'_, Repository, FileUpdateRepository, Host> {
        Updater {
            installation: &self.f.repository,
            updates: &self.updates,
            host: &self.f.host,
            key: &self.key,
            patience: Patience {
                poll: Duration::from_millis(1),
                attempts,
            },
        }
    }
    /// Publishes `tag` as the latest release, signed with this release's key.
    fn publish(&self, tag: &str, archive: &[u8]) {
        let digest = format!("{:x}", sha2::Sha256::digest(ARCHIVE_BYTES));
        let sums = format!("{digest}  {ARCHIVE}\n").into_bytes();
        let version = Version::parse(tag).unwrap();
        let signature = self.pair.sign(&signed_message(&version, &sums));
        let mut downloads = self.f.host.downloads.borrow_mut();
        downloads.insert(
            API.into(),
            format!(r#"{{"tag_name":"{tag}"}}"#).into_bytes(),
        );
        downloads.insert(url(tag, "SHA256SUMS"), sums);
        downloads.insert(url(tag, "SHA256SUMS.sig"), signature.as_ref().to_vec());
        downloads.insert(url(tag, ARCHIVE), archive.to_vec());
        fs::write(self.root.join("release/VERSION"), format!("{tag}\n")).unwrap();
    }
    fn request(&self, apply: bool, automatic: bool, idle: bool) {
        fs::write(
            &self.updates.paths.request,
            serde_json::to_vec(&UpdateRequest {
                apply,
                automatic,
                idle,
            })
            .unwrap(),
        )
        .unwrap();
    }
    fn status(&self) -> UpdateStatus {
        UpdateStatus::parse(&fs::read(&self.updates.paths.status).unwrap()).unwrap()
    }
    fn installed(&self) -> String {
        fs::read_to_string(self.f.repository.paths().application.join("VERSION")).unwrap()
    }
    fn downloaded_archive(&self) -> bool {
        self.f
            .host
            .commands
            .borrow()
            .iter()
            .any(|c| c.program == "curl" && c.args.last().is_some_and(|u| u.ends_with(ARCHIVE)))
    }
    fn ran(&self, program: &str, args: &[&str]) -> bool {
        self.f
            .host
            .commands
            .borrow()
            .iter()
            .any(|c| c.program == program && c.args == args)
    }
}

fn release() -> Release {
    let f = fixture();
    let root = f.options.repo.parent().unwrap().to_owned();
    let paths = f.repository.paths().clone();
    let application = &paths.application;
    for name in [
        "lib/libpiper.so",
        "lib/libvosk.so",
        "share/espeak-ng-data/phontab",
    ] {
        let path = application.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "installed native").unwrap();
    }
    fs::create_dir_all(application.join("models")).unwrap();
    for (name, _) in VOICE_ARTIFACTS {
        fs::write(application.join("models").join(name), "voice").unwrap();
    }
    fs::write(application.join("VERSION"), "v0.1.4\n").unwrap();
    fs::write(
        paths.root.join("hub.env"),
        "FAMBUDDY_DATABASE=existing.db\nFAMBUDDY_APP_ORIGINS=https://parent.example\n",
    )
    .unwrap();
    fs::write(
        paths.root.join("media-sandbox.conf"),
        "[Service]\nIPAddressAllow=10.0.0.0/24\n",
    )
    .unwrap();
    // What the published archive unpacks to.
    let tree = root.join("release");
    for (path, body) in [
        ("target/release/fambuddy-hub", "new hub"),
        ("target/release/fambuddy-device", "new device"),
        (
            "target/native/share/fambuddy/units/fambuddy-capture.service",
            "unit",
        ),
        (
            "devices/fambuddy/linux/systemd/fambuddy-hub.service",
            "new hub unit",
        ),
        (
            "devices/fambuddy/linux/systemd/fambuddy-agent.service",
            "new agent unit",
        ),
        (
            "devices/fambuddy/linux/systemd/fambuddy-updater.service",
            "updater",
        ),
        (
            "devices/fambuddy/linux/systemd/fambuddy-updater.timer",
            "timer",
        ),
        (
            "devices/fambuddy/linux/systemd/fambuddy-updater.path",
            "path",
        ),
        ("SHA256SUMS", "inner sums"),
    ] {
        let path = tree.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    *f.host.release.borrow_mut() = Some(tree);
    fs::create_dir_all(root.join("run")).unwrap();
    let updates = FileUpdateRepository {
        paths: UpdatePaths {
            request: root.join("run/update-request"),
            indicator: root.join("run/state"),
            status: root.join("updater/status.json"),
            state: root.join("updater-state"),
            installed: application.join("VERSION"),
        },
    };
    let rng = ring::rand::SystemRandom::new();
    let document = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let pair = Ed25519KeyPair::from_pkcs8(document.as_ref()).unwrap();
    let key = base64::engine::general_purpose::STANDARD.encode(pair.public_key().as_ref());
    Release {
        f,
        updates,
        key,
        pair,
        root,
    }
}

#[test]
fn checks_report_only_newer_releases_signed_for_their_tag() {
    let r = release();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    let status = r.updater(1).execute(true).unwrap();
    assert_eq!(
        status,
        UpdateStatus {
            installed: "v0.1.4".into(),
            available: "v0.1.5".into(),
            state: UpdateState::Available,
        }
    );
    assert_eq!(r.status(), status);
    // A check never downloads the archive, and leaves no downloads behind.
    assert!(!r.downloaded_archive());
    assert!(!r.updates.paths.state.join("download").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&r.updates.paths.status)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644);
    }
    // No downgrades: an older or equal latest release is current.
    for installed in ["v0.1.5", "v0.1.6"] {
        fs::write(
            r.f.repository.paths().application.join("VERSION"),
            installed,
        )
        .unwrap();
        assert_eq!(r.updater(1).check().unwrap().state, UpdateState::Current);
    }
    // A build without a recorded version never updates.
    fs::remove_file(r.f.repository.paths().application.join("VERSION")).unwrap();
    let unknown = r.updater(1).check().unwrap();
    assert_eq!(unknown.state, UpdateState::Unknown);
    assert_eq!(unknown.installed, "");
}

#[test]
fn untrusted_releases_are_reported_failed_and_outages_keep_the_last_report() {
    let r = release();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    r.updater(1).check().unwrap();
    // An outage changes nothing.
    *r.f.host.fail.borrow_mut() = Some(("curl".into(), "--fail".into()));
    assert!(r.updater(1).check().is_err());
    assert_eq!(r.status().state, UpdateState::Available);
    // A tampered checksum list, another key, a replayed tag and the placeholder key are
    // all untrusted: nothing is advertised.
    let tampered = |r: &Release| {
        let mut downloads = r.f.host.downloads.borrow_mut();
        let sums = downloads.get_mut(&url("v0.1.5", "SHA256SUMS")).unwrap();
        sums[0] = if sums[0] == b'a' { b'b' } else { b'a' };
    };
    tampered(&r);
    let error = r.updater(1).check().unwrap_err();
    assert!(error.to_string().contains("signature"), "{error}");
    assert_eq!(
        r.status(),
        UpdateStatus {
            installed: "v0.1.4".into(),
            available: String::new(),
            state: UpdateState::Failed,
        }
    );
    r.publish("v0.1.5", ARCHIVE_BYTES);
    let mut other = r.updater(1);
    let foreign = base64::engine::general_purpose::STANDARD.encode([3; 32]);
    other.key = &foreign;
    assert!(other.check().is_err());
    other.key = PLACEHOLDER_KEY;
    assert!(other
        .check()
        .unwrap_err()
        .to_string()
        .contains("No release key"));
    // The v0.1.5 signature served as v0.1.6.
    let replayed = r.f.host.downloads.borrow().clone();
    {
        let mut downloads = r.f.host.downloads.borrow_mut();
        downloads.insert(API.into(), br#"{"tag_name":"v0.1.6"}"#.to_vec());
        downloads.insert(
            url("v0.1.6", "SHA256SUMS"),
            replayed[&url("v0.1.5", "SHA256SUMS")].clone(),
        );
        downloads.insert(
            url("v0.1.6", "SHA256SUMS.sig"),
            replayed[&url("v0.1.5", "SHA256SUMS.sig")].clone(),
        );
    }
    assert!(r.updater(1).check().is_err());
    assert_eq!(r.status().state, UpdateState::Failed);
    // A tag that is not a release version is never fetched further.
    r.f.host
        .downloads
        .borrow_mut()
        .insert(API.into(), br#"{"tag_name":"../../evil"}"#.to_vec());
    assert!(r.updater(1).check().is_err());
}

#[test]
fn without_a_request_nothing_is_installed() {
    let r = release();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    r.f.host.capture_active.set(true);
    assert_eq!(r.updater(1).run().unwrap().state, UpdateState::Available);
    r.request(false, false, true);
    assert_eq!(
        r.updater(1).execute(false).unwrap().state,
        UpdateState::Available
    );
    assert!(!r.downloaded_archive());
    assert!(r.f.host.capture_active.get());
    assert_eq!(r.installed(), "v0.1.4\n");
}

#[test]
fn an_idle_buddy_installs_the_verified_release_and_restores_listening() {
    let r = release();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    r.f.host.capture_active.set(true);
    let units = &r.f.repository.paths().units;
    fs::create_dir_all(units.join("getty@tty1.service.d")).unwrap();
    fs::write(
        units.join("getty@tty1.service.d/buddy-screen.conf"),
        "screen",
    )
    .unwrap();
    // Asked while busy: the updater waits until the agent reports idle.
    r.request(true, true, false);
    r.f.host.on_pause.borrow_mut().extend([
        (
            r.updates.paths.request.clone(),
            br#"{"apply":true,"automatic":true,"idle":false}"#.to_vec(),
        ),
        (
            r.updates.paths.request.clone(),
            br#"{"apply":true,"automatic":true,"idle":true}"#.to_vec(),
        ),
    ]);
    let status = r.updater(10).run().unwrap();
    assert_eq!(r.f.host.pauses.get(), 2);
    assert_eq!(
        status,
        UpdateStatus {
            installed: "v0.1.5".into(),
            available: "v0.1.5".into(),
            state: UpdateState::Current,
        }
    );
    assert_eq!(r.status(), status);
    assert_eq!(r.installed(), "v0.1.5\n");
    let application = &r.f.repository.paths().application;
    assert_eq!(
        fs::read_to_string(application.join("bin/fambuddy-device")).unwrap(),
        "new device"
    );
    // The release reused the installed native libraries.
    assert_eq!(
        fs::read_to_string(application.join("lib/libvosk.so")).unwrap(),
        "installed native"
    );
    assert_eq!(
        fs::read_to_string(units.join("fambuddy-updater.timer")).unwrap(),
        "timer"
    );
    // Capture stopped before the swap and came back afterwards, with the screen.
    assert!(r.ran(
        "systemctl",
        &[
            "stop",
            "fambuddy-capture.service",
            "fambuddy-indicator.service"
        ]
    ));
    assert!(r.ran("systemctl", &["start", "fambuddy-indicator.service"]));
    assert!(r.ran("systemctl", &["start", "fambuddy-capture.service"]));
    assert!(r.ran("systemctl", &["restart", "getty@tty1.service"]));
    assert!(r.f.host.capture_active.get());
    // No parent mute was needed; the agent still had to authenticate.
    let commands = r.f.host.commands.borrow();
    let stop = commands
        .iter()
        .position(|c| c.args.first().is_some_and(|a| a == "stop") && c.args.len() == 3)
        .unwrap();
    let swap =
        r.f.repository
            .events
            .borrow()
            .iter()
            .position(|e| *e == "swap");
    assert!(swap.is_some());
    assert!(commands
        .iter()
        .skip(stop)
        .any(|c| c.args.iter().any(|a| a == "gateway-status")));
    assert!(!r.updates.paths.state.join("download").exists());
}

#[test]
fn busy_buddies_and_withdrawn_requests_are_not_interrupted() {
    let r = release();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    // Speaking, by the indicator, even though the agent said idle.
    r.request(true, false, true);
    fs::write(&r.updates.paths.indicator, "speaking\n").unwrap();
    assert_eq!(r.updater(3).run().unwrap().state, UpdateState::Available);
    assert_eq!(r.f.host.pauses.get(), 2);
    assert_eq!(r.installed(), "v0.1.4\n");
    // A stale indicator means the agent is not running: not busy.
    let stale = std::time::SystemTime::now() - Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(&r.updates.paths.indicator)
        .unwrap()
        .set_modified(stale)
        .unwrap();
    assert_eq!(r.updates.indicator(), None);
    // The request is withdrawn while waiting.
    r.request(true, false, false);
    r.f.host.on_pause.borrow_mut().push_back((
        r.updates.paths.request.clone(),
        br#"{"apply":false,"automatic":false,"idle":true}"#.to_vec(),
    ));
    assert_eq!(r.updater(5).run().unwrap().state, UpdateState::Available);
    assert_eq!(r.installed(), "v0.1.4\n");
    // A request removed while waiting ends the wait too.
    r.request(true, false, false);
    let request = r.updates.paths.request.clone();
    r.f.host
        .on_pause
        .borrow_mut()
        .push_back((request.clone(), b"{".to_vec()));
    assert_eq!(r.updater(5).run().unwrap().state, UpdateState::Available);
    assert_eq!(r.installed(), "v0.1.4\n");
}

#[test]
fn a_mismatched_archive_fails_and_only_a_parent_retries_it() {
    let r = release();
    r.publish("v0.1.5", b"another archive");
    r.request(true, true, true);
    let error = r.updater(1).run().unwrap_err();
    assert!(error.to_string().contains("signed checksum"), "{error}");
    assert_eq!(r.status().state, UpdateState::Failed);
    assert_eq!(
        r.updates.failed_version().unwrap().as_deref(),
        Some("v0.1.5")
    );
    assert_eq!(r.installed(), "v0.1.4\n");
    assert!(!r.f.repository.events.borrow().contains(&"swap"));
    // Automatic updates do not retry it.
    r.f.host.commands.borrow_mut().clear();
    assert_eq!(r.updater(1).run().unwrap().state, UpdateState::Failed);
    assert!(!r.downloaded_archive());
    // A parent's "update now" does, and a good archive installs.
    r.publish("v0.1.5", ARCHIVE_BYTES);
    r.request(true, false, true);
    assert_eq!(r.updater(1).run().unwrap().state, UpdateState::Current);
    assert_eq!(r.updates.failed_version().unwrap(), None);
    assert_eq!(r.installed(), "v0.1.5\n");
}

#[test]
fn archives_for_another_version_or_with_bad_contents_are_refused() {
    let r = release();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    fs::write(r.root.join("release/VERSION"), "v0.1.9\n").unwrap();
    r.request(true, false, true);
    let error = r.updater(1).run().unwrap_err();
    assert!(error.to_string().contains("another version"), "{error}");
    assert_eq!(r.status().state, UpdateState::Failed);
    r.publish("v0.1.5", ARCHIVE_BYTES);
    *r.f.host.fail.borrow_mut() = Some(("sha256sum".into(), "--check".into()));
    assert!(r.updater(1).run().is_err());
    assert_eq!(r.installed(), "v0.1.4\n");
    assert_eq!(
        r.updates.failed_version().unwrap().as_deref(),
        Some("v0.1.5")
    );
    // A failed archive download is an outage, not a failed release.
    r.updates.store_failed_version(None).unwrap();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    r.f.host
        .downloads
        .borrow_mut()
        .insert(url("v0.1.5", ARCHIVE), vec![]);
    assert!(r.updater(1).run().is_err());
    assert_eq!(r.updates.failed_version().unwrap(), None);
    assert_eq!(r.status().state, UpdateState::Available);
}

#[test]
fn a_failed_install_rolls_back_and_restores_listening() {
    let r = release();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    r.f.host.capture_active.set(true);
    r.request(true, true, true);
    *r.f.host.fail.borrow_mut() = Some(("systemctl".into(), "daemon-reload".into()));
    assert!(r.updater(1).run().is_err());
    assert!(r.f.repository.events.borrow().contains(&"rollback"));
    assert!(r
        .f
        .repository
        .paths()
        .application
        .join("old-runtime")
        .is_file());
    assert_eq!(r.installed(), "v0.1.4\n");
    assert_eq!(
        r.status(),
        UpdateStatus {
            installed: "v0.1.4".into(),
            available: "v0.1.5".into(),
            state: UpdateState::Failed,
        }
    );
    assert_eq!(
        r.updates.failed_version().unwrap().as_deref(),
        Some("v0.1.5")
    );
    assert!(r.f.host.capture_active.get());
}

#[test]
fn updater_files_refuse_links_oversized_files_and_unexpected_directories() {
    let r = release();
    let paths = &r.updates.paths;
    assert_eq!(r.updates.request().unwrap(), None);
    // A link planted by the agent is not followed.
    std::os::unix::fs::symlink(r.root.join("etc/hub.env"), &paths.request).unwrap();
    assert!(r.updates.request().is_err());
    fs::remove_file(&paths.request).unwrap();
    fs::write(&paths.request, vec![b' '; MAX_EXCHANGE as usize + 1]).unwrap();
    assert!(r.updates.request().is_err());
    fs::remove_file(&paths.request).unwrap();
    fs::create_dir(&paths.request).unwrap();
    assert!(r.updates.request().is_err());
    // Writing the status replaces a planted link instead of writing through it.
    fs::create_dir_all(paths.status.parent().unwrap()).unwrap();
    let target = r.root.join("victim");
    fs::write(&target, "keep").unwrap();
    std::os::unix::fs::symlink(&target, &paths.status).unwrap();
    r.updates.store_status(&UpdateStatus::default()).unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    assert!(fs::symlink_metadata(&paths.status).unwrap().is_file());
    // Fresh indicator states are read; the failed record round-trips.
    fs::write(&paths.indicator, "live-talk\n").unwrap();
    assert_eq!(r.updates.indicator().as_deref(), Some("live-talk"));
    r.updates.store_failed_version(Some("v0.1.5")).unwrap();
    r.updates.store_failed_version(None).unwrap();
    r.updates.store_failed_version(None).unwrap();
    assert_eq!(r.updates.failed_version().unwrap(), None);
    // Staging is root-only and only its own directory is ever removed.
    let staging = r.updates.staging().unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&staging).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    assert!(staging.join("bundle").is_dir());
    assert!(r.updates.remove_staging(&r.root).is_err());
    assert!(r.root.is_dir());
    r.updates.remove_staging(&staging).unwrap();
    r.updates.remove_staging(&staging).unwrap();
    assert!(r.updates.read(&r.root.join("etc/hub.env"), 4).is_err());
    // Empty or missing installed versions are unknown.
    fs::write(r.f.repository.paths().application.join("VERSION"), "\n").unwrap();
    assert_eq!(r.updates.installed_version().unwrap(), None);
}

#[test]
fn release_scripts_sign_exactly_what_devices_verify() {
    use std::process::Command;
    let openssl3 = Command::new("openssl")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"OpenSSL 3"));
    if !openssl3 {
        eprintln!("Skipped: the release scripts need OpenSSL 3");
        return;
    }
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release");
    let generated = Command::new("bash")
        .arg(scripts.join("generate-signing-key.sh"))
        .output()
        .unwrap();
    assert!(generated.status.success());
    let text = String::from_utf8(generated.stdout).unwrap();
    let start = text.find("-----BEGIN PRIVATE KEY-----").unwrap();
    let end = text.find("-----END PRIVATE KEY-----").unwrap() + "-----END PRIVATE KEY-----".len();
    let private = &text[start..end];
    let public = text
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("pub const RELEASE_PUBLIC_KEY: &str = \"")
        })
        .and_then(|rest| rest.strip_suffix("\";"))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let sums = dir.path().join("SHA256SUMS");
    let digest = "ab".repeat(32);
    fs::write(&sums, format!("{digest}  {ARCHIVE}\n")).unwrap();
    let signature = dir.path().join("SHA256SUMS.sig");
    let sign = |tag: &str, key: Option<&str>| {
        let mut command = Command::new("bash");
        command
            .arg(scripts.join("sign-sums.sh"))
            .arg(tag)
            .arg(&sums)
            .arg(&signature)
            .env_remove("VBUDDY_RELEASE_SIGNING_KEY");
        if let Some(key) = key {
            command.env("VBUDDY_RELEASE_SIGNING_KEY", key);
        }
        command.output().unwrap()
    };
    let signed = sign("v0.1.7", Some(private));
    assert!(
        signed.status.success(),
        "{}",
        String::from_utf8_lossy(&signed.stderr)
    );
    assert!(String::from_utf8_lossy(&signed.stdout).contains(public));
    let bytes = fs::read(&signature).unwrap();
    let body = fs::read(&sums).unwrap();
    assert_eq!(
        verify_release(public, &Version::parse("v0.1.7").unwrap(), &body, &bytes).unwrap(),
        digest
    );
    assert!(verify_release(public, &Version::parse("v0.1.8").unwrap(), &body, &bytes).is_err());
    // No key, or a tag devices cannot install, publishes nothing.
    fs::remove_file(&signature).unwrap();
    assert!(!sign("v0.1.7", None).status.success());
    assert!(!sign("v0.1.7-rc1", Some(private)).status.success());
    assert!(!signature.exists());
}

#[test]
fn a_release_whose_agent_cannot_authenticate_is_rolled_back() {
    let r = release();
    r.publish("v0.1.5", ARCHIVE_BYTES);
    r.request(true, false, true);
    r.f.host.unauthenticated.set(true);
    assert!(r.updater(1).run().is_err());
    assert!(r.f.repository.events.borrow().contains(&"rollback"));
    assert_eq!(r.installed(), "v0.1.4\n");
    assert_eq!(r.status().state, UpdateState::Failed);
}

#[test]
fn updater_directories_and_writes_fail_cleanly() {
    let r = release();
    let paths = &r.updates.paths;
    // A leftover download from an interrupted run is replaced.
    let first = r.updates.staging().unwrap();
    fs::write(first.join("leftover"), "old").unwrap();
    let second = r.updates.staging().unwrap();
    assert!(!second.join("leftover").exists());
    // A status path that is a directory cannot be replaced; nothing is left behind.
    fs::create_dir_all(&paths.status).unwrap();
    assert!(r.updates.store_status(&UpdateStatus::default()).is_err());
    let parent = paths.status.parent().unwrap();
    assert_eq!(fs::read_dir(parent).unwrap().count(), 1);
    // A state directory that is a file is refused.
    let broken = FileUpdateRepository {
        paths: UpdatePaths {
            state: r.root.join("etc/hub.env"),
            ..paths.clone()
        },
    };
    assert!(broken.staging().is_err());
    assert!(broken.store_failed_version(Some("v1")).is_err());
}

#[test]
fn linked_state_directories_and_unwritable_bundles_are_refused() {
    let r = release();
    let elsewhere = r.root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, r.root.join("linked-state")).unwrap();
    let linked = FileUpdateRepository {
        paths: UpdatePaths {
            state: r.root.join("linked-state"),
            ..r.updates.paths.clone()
        },
    };
    assert!(linked.staging().is_err());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    let bundle = r.root.join("bundle");
    fs::create_dir_all(&bundle).unwrap();
    fs::write(bundle.join("target"), "not a directory").unwrap();
    assert!(r
        .updates
        .prepare_bundle(&bundle, &r.f.repository.paths().application)
        .is_err());
}

#[test]
fn unreadable_updater_files_are_errors_or_absent_never_trusted() {
    let r = release();
    // Paths beneath a regular file cannot be opened: an error, not "missing".
    let blocked = FileUpdateRepository {
        paths: UpdatePaths {
            request: r.root.join("etc/hub.env/request"),
            indicator: r.root.join("etc/hub.env/state"),
            status: r.root.join("etc/hub.env/status.json"),
            state: r.root.join("etc/hub.env/state-dir"),
            installed: r.root.join("etc/hub.env/VERSION"),
        },
    };
    assert!(blocked.request().is_err());
    assert!(blocked.installed_version().is_err());
    assert!(blocked.failed_version().is_err());
    assert!(blocked.store_status(&UpdateStatus::default()).is_err());
    assert_eq!(blocked.indicator(), None);
    // An oversized indicator is ignored; a directory is no indicator.
    fs::write(&r.updates.paths.indicator, "x".repeat(100)).unwrap();
    assert_eq!(r.updates.indicator(), None);
    fs::remove_file(&r.updates.paths.indicator).unwrap();
    fs::create_dir(&r.updates.paths.indicator).unwrap();
    assert_eq!(r.updates.indicator(), None);
    // A malformed request is an error, so the updater treats it as no request.
    fs::write(&r.updates.paths.request, b"{\"apply\":true}").unwrap();
    assert!(r.updates.request().is_err());
    assert!(r.updates.read(&r.root.join("missing"), 10).is_err());
    assert!(r.updates.digest(&r.root.join("missing")).is_err());
}

#[test]
fn a_release_with_its_own_native_libraries_keeps_them_and_older_releases_reuse_installed() {
    let r = release();
    let application = r.f.repository.paths().application.clone();
    fs::create_dir_all(application.join("lib")).unwrap();
    fs::write(application.join("lib/libpiper.so"), "installed").unwrap();
    let bundle = r.root.join("self-contained");
    fs::create_dir_all(bundle.join("target/native/lib")).unwrap();
    fs::write(bundle.join("target/native/lib/libpiper.so"), "release").unwrap();
    r.updates.prepare_bundle(&bundle, &application).unwrap();
    assert_eq!(
        fs::read(bundle.join("target/native/lib/libpiper.so")).unwrap(),
        b"release"
    );
    let older = r.root.join("older");
    fs::create_dir_all(&older).unwrap();
    r.updates.prepare_bundle(&older, &application).unwrap();
    assert_eq!(
        fs::read(older.join("target/native/lib/libpiper.so")).unwrap(),
        b"installed"
    );
}
