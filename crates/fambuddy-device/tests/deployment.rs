//! Workflow proofs use real private/staging files and an injected, inert host.
use fambuddy_device::{
    application::{
        ports::deployment::*,
        services::deployment::{
            configuration, firewall, identity, models, provision, upgrade, verification,
        },
    },
    domain::deployment::*,
    repositories::{installation::InstallationRepository, models::FileModelRepository},
    Result,
};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

fn current_owner(path: &Path) -> Account {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path).unwrap();
        Account {
            uid: m.uid(),
            gid: m.gid(),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Account { uid: 0, gid: 0 }
    }
}
struct Host {
    owner: Account,
    commands: RefCell<Vec<CommandSpec>>,
    fail: RefCell<Option<(String, String)>>,
    muted: Cell<bool>,
    root: Cell<bool>,
    capture_active: Cell<bool>,
    public: Cell<bool>,
    available: Cell<bool>,
    core_active: Cell<bool>,
    network: RefCell<std::collections::BTreeMap<String, Vec<u8>>>,
    selection: Cell<usize>,
    /// Bodies served for exact download URLs (the signed updater).
    downloads: RefCell<std::collections::BTreeMap<String, Vec<u8>>>,
    /// The tree `tar` "extracts" into its target directory.
    release: RefCell<Option<PathBuf>>,
    /// Files written, one per pause, while the updater waits.
    on_pause: RefCell<std::collections::VecDeque<(PathBuf, Vec<u8>)>>,
    pauses: Cell<usize>,
    /// The agent's credential is refused by the hub.
    unauthenticated: Cell<bool>,
    /// Outputs for exact command lines (program and arguments joined by spaces).
    recorded: RefCell<std::collections::BTreeMap<String, Vec<u8>>>,
    /// The screen account exists.
    viewer: Cell<bool>,
}
impl Host {
    fn new(owner: Account) -> Self {
        Self {
            owner,
            commands: RefCell::new(vec![]),
            fail: RefCell::new(None),
            muted: Cell::new(true),
            root: Cell::new(true),
            capture_active: Cell::new(false),
            public: Cell::new(true),
            available: Cell::new(true),
            core_active: Cell::new(true),
            network: RefCell::new(std::collections::BTreeMap::new()),
            selection: Cell::new(0),
            downloads: RefCell::new(std::collections::BTreeMap::new()),
            release: RefCell::new(None),
            on_pause: RefCell::new(std::collections::VecDeque::new()),
            pauses: Cell::new(0),
            unauthenticated: Cell::new(false),
            recorded: RefCell::new(std::collections::BTreeMap::new()),
            viewer: Cell::new(true),
        }
    }
}
impl DeploymentHost for Host {
    fn choose_network(&self, _choices: &[String]) -> Result<usize> {
        Ok(self.selection.get())
    }

    fn run(&self, c: &CommandSpec) -> Result<CommandOutput> {
        self.commands.borrow_mut().push(c.clone());
        if self
            .fail
            .borrow()
            .as_ref()
            .is_some_and(|(p, a)| p == &c.program && c.args.first() == Some(a))
        {
            self.fail.borrow_mut().take();
            return Err("Injected native host failure".into());
        }
        let mut success = true;
        let mut out = self
            .network
            .borrow()
            .get(&format!(
                "{}:{}",
                c.program,
                c.args.first().map(String::as_str).unwrap_or_default()
            ))
            .cloned()
            .unwrap_or_default();
        let line = std::iter::once(c.program.as_str())
            .chain(c.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(recorded) = self.recorded.borrow().get(&line) {
            out = recorded.clone();
        }
        if c.program == "id" {
            success = self.viewer.get();
        }
        if c.program == "tar" {
            if let (Some(tree), Some(index)) = (
                self.release.borrow().clone(),
                c.args.iter().position(|s| s == "--directory"),
            ) {
                copy_tree(&tree, Path::new(&c.args[index + 1]))?;
            }
        }
        if c.program == "systemctl"
            && c.args
                .iter()
                .skip(1)
                .any(|s| s.contains("capture") || s.contains("indicator"))
        {
            match c.args[0].as_str() {
                "stop" => self.capture_active.set(false),
                "start" => self.capture_active.set(true),
                _ => {}
            }
        }
        if c.program == "systemctl"
            && c.args.first().is_some_and(|s| s == "is-active")
            && c.args.iter().any(|s| s == "--quiet")
        {
            success = if c
                .args
                .iter()
                .any(|s| s.contains("capture") || s.contains("indicator"))
            {
                self.capture_active.get()
            } else {
                self.core_active.get()
            };
        }
        if c.args.iter().any(|s| s == "gateway-status") {
            out = serde_json::to_vec(&json!([{"muted":self.muted.get()}]))?;
            if self.unauthenticated.get() {
                out = b"[]".to_vec();
            }
        }
        if c.args.iter().any(|s| s == "tcp-probe") {
            success = c.args.iter().any(|s| s == "fambuddy-agent")
                && c.args.iter().any(|s| s == "127.0.0.1");
        }
        if c.args.last().is_some_and(|s| s == "init") {
            out = serde_json::to_vec(
                &json!({"family":"family","device":"device","credential":"private-device-token"}),
            )?;
        }
        if c.program == "curl" && c.args.iter().any(|s| s == "--dump-header") {
            out =
                b"HTTP/1.1 204\r\nAccess-Control-Allow-Origin: https://parent.example\r\n".to_vec();
        }
        if c.program == "curl" && !c.args.iter().any(|s| s == "--dump-header") {
            if let Some(index) = c.args.iter().position(|s| s == "--output") {
                let path = Path::new(&c.args[index + 1]);
                if let Some(body) = c
                    .args
                    .last()
                    .and_then(|url| self.downloads.borrow().get(url).cloned())
                {
                    // An empty body stands for an unreachable URL.
                    if body.is_empty() {
                        return Err("Injected unreachable download".into());
                    }
                    fs::write(path, body)?;
                    return Ok(CommandOutput {
                        success,
                        stdout: out,
                        stderr: vec![],
                    });
                }
                fs::write(
                    path,
                    if path.extension().is_some_and(|s| s == "json") {
                        br#"{"audio":{"sample_rate":22050}}"#.as_slice()
                    } else {
                        b"verified-fixture".as_slice()
                    },
                )?;
            }
        }
        Ok(CommandOutput {
            success,
            stdout: out,
            stderr: vec![],
        })
    }
    fn resolve(&self, _h: &str, _p: u16, _t: Transport) -> Result<Vec<IpAddr>> {
        Ok(vec![if self.public.get() {
            "1.1.1.1"
        } else {
            "127.0.0.1"
        }
        .parse()?])
    }
    fn account(&self, name: &str) -> Result<Account> {
        Ok(if name == "root" {
            self.owner
        } else {
            Account {
                uid: match name {
                    "fambuddy-hub" => 101,
                    "fambuddy-agent" => 102,
                    "buddyscreen" => 104,
                    _ => 103,
                },
                gid: 100,
            }
        })
    }
    fn effective_uid(&self) -> u32 {
        if self.root.get() {
            0
        } else {
            1000
        }
    }
    fn random_key(&self) -> Result<[u8; 32]> {
        Ok([7; 32])
    }
    fn available(&self, _p: &str) -> bool {
        self.available.get()
    }
}
impl fambuddy_device::application::ports::update::UpdateHost for Host {
    fn pause(&self, _duration: Duration) -> Result<()> {
        self.pauses.set(self.pauses.get() + 1);
        if let Some((path, body)) = self.on_pause.borrow_mut().pop_front() {
            fs::write(path, body)?;
        }
        Ok(())
    }
}
fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
struct Repository {
    inner: InstallationRepository,
    events: RefCell<Vec<&'static str>>,
    writes: RefCell<Vec<PrivateFile>>,
    bad_hash: Cell<bool>,
    sample_rate: Cell<u32>,
}
impl ConfigurationRepository for Repository {
    fn text(&self, p: &Path) -> Result<String> {
        self.inner.text(p)
    }
    fn exists(&self, p: &Path) -> bool {
        ConfigurationRepository::exists(&self.inner, p)
    }
}
impl ModelRepository for Repository {
    fn prepare(&self, p: &Path) -> Result<()> {
        FileModelRepository.prepare(p)
    }
    fn digest(&self, p: &Path) -> Result<String> {
        if self.bad_hash.get() {
            return Ok("mismatch".into());
        }
        let name = p.file_name().unwrap().to_string_lossy();
        // The on-device AI model verifies when it holds what the fake download wrote.
        if name == fambuddy_device::domain::local_ai::MODEL_FILE {
            return Ok(if fs::read(p)? == b"verified-fixture" {
                fambuddy_device::domain::local_ai::MODEL_SHA256.into()
            } else {
                "tampered".into()
            });
        }
        Ok(VOICE_ARTIFACTS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, hash)| *hash)
            .or_else(|| {
                VOSK_ARTIFACTS
                    .iter()
                    .find(|(n, _)| format!("{n}.zip") == name)
                    .map(|(_, hash)| *hash)
            })
            .unwrap_or("invalid")
            .to_owned())
    }
    fn model_json(&self, _p: &Path) -> Result<serde_json::Value> {
        Ok(json!({"audio":{"sample_rate":self.sample_rate.get()}}))
    }
    fn exists(&self, p: &Path) -> bool {
        p.is_file()
    }
    fn create_stage(&self, p: &Path) -> Result<PathBuf> {
        FileModelRepository.create_stage(p)
    }
    fn promote(&self, from: &Path, to: &Path) -> Result<()> {
        self.events.borrow_mut().push("promote");
        FileModelRepository.promote(from, to)
    }
    fn remove_stage(&self, p: &Path) -> Result<()> {
        self.events.borrow_mut().push("cleanup");
        FileModelRepository.remove_stage(p)
    }
    fn extract(&self, _a: &Path, d: &Path, n: &str) -> Result<()> {
        self.events.borrow_mut().push("extract");
        fs::create_dir(d.join(n))?;
        Ok(())
    }
}
impl DeploymentRepository for Repository {
    fn paths(&self) -> &InstallationPaths {
        self.inner.paths()
    }
    fn require_fresh(&self) -> Result<()> {
        self.inner.require_fresh()
    }
    fn require_existing(&self, h: &Path, d: &Path) -> Result<()> {
        self.inner.require_existing(h, d)
    }
    fn private_file(&self, f: &PrivateFile) -> Result<()> {
        self.writes.borrow_mut().push(f.clone());
        if f.owner == current_owner(&self.inner.paths.root) {
            self.inner.private_file(f)?;
        }
        Ok(())
    }
    fn replace_private(&self, p: &Path, b: &[u8]) -> Result<()> {
        self.inner.replace_private(p, b)
    }
    fn write_file(&self, f: &PrivateFile) -> Result<()> {
        self.writes.borrow_mut().push(f.clone());
        self.inner.write_file(&PrivateFile {
            owner: current_owner(&self.inner.paths.root),
            ..f.clone()
        })
    }
    fn remove_file(&self, p: &Path) -> Result<()> {
        self.inner.remove_file(p)
    }
    fn finalize_tls(&self, _a: Account) -> Result<()> {
        self.events.borrow_mut().push("tls");
        Ok(())
    }
    fn create_backup(&self, r: &str) -> Result<PathBuf> {
        self.events.borrow_mut().push("backup");
        self.inner.create_backup(r)
    }
    fn stage_application(&self, p: &StageApplication) -> Result<()> {
        self.events.borrow_mut().push("stage");
        self.inner.stage_application(p)
    }
    fn install_application(&self, p: &Path) -> Result<()> {
        self.inner.install_application(p)
    }
    fn backup_configuration(&self, p: &Path) -> Result<()> {
        self.inner.backup_configuration(p)
    }
    fn save_units(&self, b: &Path, p: &[PathBuf]) -> Result<Vec<UnitBackup>> {
        self.inner.save_units(b, p)
    }
    fn swap_application(&self, b: &Path, s: &Path) -> Result<()> {
        self.events.borrow_mut().push("swap");
        self.inner.swap_application(b, s)
    }
    fn apply_configuration(&self, f: &ConfigurationFiles) -> Result<()> {
        self.events.borrow_mut().push("apply");
        self.inner.apply_configuration(f)
    }
    fn install_units(&self, r: &Path, s: &[(String, String)]) -> Result<()> {
        self.inner.install_units(r, s)
    }
    fn install_dropins(&self, f: &[(PathBuf, String)]) -> Result<()> {
        self.inner.install_dropins(f)
    }
    fn rollback(&self, b: &Path, s: bool, f: &ConfigurationFiles, u: &[UnitBackup]) -> Result<()> {
        self.events.borrow_mut().push("rollback");
        self.inner.rollback(b, s, f, u)
    }
    fn display_bundle_available(&self, r: &Path) -> bool {
        self.inner.display_bundle_available(r)
    }
}
struct Fixture {
    _temp: tempfile::TempDir,
    repository: Repository,
    host: Host,
    options: UpgradeOptions,
}
fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for name in [
        "lib/libpiper.so",
        "lib/libvosk.so",
        // The phoneme table a real bundle carries; the installer looks for it by name.
        "share/espeak-ng-data/phontab",
    ] {
        let path = root.join("repo/target/native").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "native fixture").unwrap();
    }
    let paths = InstallationPaths {
        root: root.join("etc"),
        application: root.join("app"),
        units: root.join("units"),
        backups: root.join("backups"),
        lock: root.join("lock"),
        system: root.join("system"),
    };
    for path in [
        paths.root.join("hub"),
        paths.root.join("agent"),
        paths.application.join("bin"),
        paths.units.clone(),
        root.join("models"),
        root.join("repo/devices/fambuddy/linux/systemd"),
    ] {
        fs::create_dir_all(path).unwrap();
    }
    fs::write(
        paths.root.join("hub.env"),
        "FAMBUDDY_DATABASE=existing.db\nFAMBUDDY_APP_ORIGINS=https://old.example\n",
    )
    .unwrap();
    fs::write(paths.root.join("hub/database.key"), [9; 32]).unwrap();
    fs::write(paths.root.join("agent/device.token"), "existing-secret").unwrap();
    fs::write(
        paths.root.join("provider-hosts"),
        "# approved\n127.0.0.1 localhost\n1.1.1.1 api.openai.com\n",
    )
    .unwrap();
    fs::write(paths.root.join("agent.json"),serde_json::to_vec(&json!({"credential_file":"existing.token","voice_feedback":false,"display_enabled":false,"webrtc":false})).unwrap()).unwrap();
    fs::write(paths.application.join("old-runtime"), "previous").unwrap();
    for name in ["fambuddy-agent.service", "fambuddy-hub.service"] {
        fs::write(paths.units.join(name), "old unit").unwrap();
        fs::write(
            root.join("repo/devices/fambuddy/linux/systemd").join(name),
            "native unit",
        )
        .unwrap();
    }
    for (name, _) in VOICE_ARTIFACTS {
        fs::write(root.join("models").join(name), "voice fixture").unwrap();
    }
    fs::write(root.join("hub-binary"), "hub").unwrap();
    fs::write(root.join("device-binary"), "device").unwrap();
    let host = Host::new(current_owner(&paths.root));
    let repository = Repository {
        inner: InstallationRepository::new(paths),
        events: RefCell::new(vec![]),
        writes: RefCell::new(vec![]),
        bad_hash: Cell::new(false),
        sample_rate: Cell::new(22050),
    };
    let options = UpgradeOptions {
        repo: root.join("repo"),
        hub_binary: root.join("hub-binary"),
        device_binary: root.join("device-binary"),
        models: root.join("models"),
        app_origin: "https://parent.example/".into(),
        networks: vec!["10.0.0.0/24".into()],
        media: MediaOptions::default(),
        hardware: None,
        role: None,
    };
    Fixture {
        _temp: temp,
        repository,
        host,
        options,
    }
}
fn accounts() -> [Account; 3] {
    [
        Account { uid: 101, gid: 100 },
        Account { uid: 102, gid: 100 },
        Account { uid: 103, gid: 100 },
    ]
}

#[test]
fn private_network_origin_and_turn_validation_do_not_grant_arbitrary_egress() {
    for address in [
        "2001::1",
        "2001:db8::1",
        "2002::1",
        "3fff::1",
        "::ffff:127.0.0.1",
    ] {
        assert!(
            !configuration::public_address(address.parse().unwrap()),
            "{address}"
        );
    }
    for address in ["2606:4700:4700::1111", "2001:3::1", "::ffff:1.1.1.1"] {
        assert!(
            configuration::public_address(address.parse().unwrap()),
            "{address}"
        );
    }
    for value in [
        "http://parent.example",
        "https://user:pass@parent.example",
        "https://parent.example/path",
        "https://parent.example?key=secret",
        "https://parent.example/#frag",
        "https://parent.example,evil",
    ] {
        assert!(configuration::app_origin(value).is_err(), "{value}")
    }
    assert_eq!(
        configuration::app_origin("https://PARENT.example:443/").unwrap(),
        "https://parent.example"
    );
    assert!(configuration::relay_origin("https://parent.example:444").is_err());
    for network in ["0.0.0.0/0", "1.1.1.0/24", "10.0.0.1/24", "::/0"] {
        assert!(
            configuration::home_networks(&[network.into()]).is_err(),
            "{network}"
        )
    }
    let f = fixture();
    let mut hosts = "# keep\n1.1.1.1 old.example\n".into();
    let (urls, endpoints) = configuration::configure_turn(
        &f.host,
        &[
            "turn:relay.example:3478?transport=udp".into(),
            "turn:relay.example:3478?transport=udp".into(),
        ],
        &mut hosts,
    )
    .unwrap();
    assert_eq!(urls.len(), 1);
    assert_eq!(endpoints[0].transport, Transport::Udp);
    assert!(hosts.contains("old.example"));
    for url in [
        "https://relay.example",
        "turns:relay.example?transport=udp",
        "turn:127.0.0.1:0",
        "turn:relay.example?token=secret",
    ] {
        assert!(
            configuration::configure_turn(&f.host, &[url.into()], &mut hosts).is_err(),
            "{url}"
        )
    }
    f.host.public.set(false);
    assert!(
        configuration::configure_turn(&f.host, &["turn:relay.example".into()], &mut hosts).is_err()
    );
}
#[test]
fn firewall_keeps_capture_networkless_and_hub_reply_only_with_pinned_media() {
    let f = fixture();
    let output = f.repository.paths().root.join("isolated.nft");
    f.host.root.set(false);
    assert!(firewall::install(
        &f.repository,
        &f.host,
        &["10.0.0.0/24".into()],
        &["1.1.1.1".parse().unwrap()],
        &output
    )
    .is_err());
    assert!(!output.exists());
    f.host.root.set(true);
    firewall::install(
        &f.repository,
        &f.host,
        &["10.0.0.0/24".into()],
        &["1.1.1.1".parse().unwrap()],
        &output,
    )
    .unwrap();
    assert!(fs::read_to_string(&output)
        .unwrap()
        .contains("table inet fambuddy"));
    assert!(firewall::install(
        &f.repository,
        &f.host,
        &["10.0.0.0/24".into()],
        &["1.1.1.1".parse().unwrap()],
        &output
    )
    .is_err());
    let media = [TurnEndpoint {
        address: "1.1.1.1".parse().unwrap(),
        port: 3478,
        transport: Transport::Udp,
    }];
    let rules = firewall::rules(
        &accounts(),
        &["10.0.0.0/24".into()],
        &["1.1.1.1".parse().unwrap()],
        &media,
    )
    .unwrap();
    assert!(rules.contains("meta skuid 103 drop"));
    assert!(rules.contains("meta skuid 101 ct direction reply ct state established accept"));
    assert!(rules.contains("meta skuid 102 ip daddr 1.1.1.1 udp dport 3478 accept"));
    assert!(rules.contains("flush table inet fambuddy"));
    assert!(!rules.contains("flush ruleset"));
    // The gateway is admitted from loopback and the home LAN only.
    assert!(rules.contains("iifname \"lo\" tcp dport 5443 accept"));
    assert!(rules.contains("ip saddr 10.0.0.0/24 tcp dport 5443 accept"));
    // Anything else is rejected, not dropped, so a client on an address this
    // ruleset does not admit fails at once instead of stalling until it times out.
    assert!(rules.contains("tcp dport 5443 reject with icmpx type port-unreachable"));
    assert!(!rules.contains("tcp dport 5443 drop"));
    let mut invalid = accounts();
    invalid[1] = invalid[0];
    assert!(firewall::rules(
        &invalid,
        &["10.0.0.0/24".into()],
        &["1.1.1.1".parse().unwrap()],
        &[]
    )
    .is_err());
}
#[test]
fn native_upgrade_preserves_identity_and_rolls_back_application_configuration_and_units() {
    for failure in [
        None,
        Some(("systemctl", "daemon-reload")),
        Some(("nft", "-f")),
        Some(("systemctl", "start")),
    ] {
        let fail = failure.is_some();
        let f = fixture();
        let old = f
            .repository
            .text(&f.repository.paths().root.join("hub.env"))
            .unwrap();
        if let Some((program, argument)) = failure {
            *f.host.fail.borrow_mut() = Some((program.into(), argument.into()));
        }
        let result = upgrade::upgrade(&f.repository, &f.host, &f.options);
        assert_eq!(result.is_err(), fail);
        assert_eq!(
            fs::read(f.repository.paths().root.join("agent/device.token")).unwrap(),
            b"existing-secret"
        );
        assert_eq!(
            fs::read(f.repository.paths().root.join("hub/database.key")).unwrap(),
            [9; 32]
        );
        if fail {
            assert!(f
                .repository
                .paths()
                .application
                .join("old-runtime")
                .is_file());
            assert_eq!(
                f.repository
                    .text(&f.repository.paths().root.join("hub.env"))
                    .unwrap(),
                old
            );
            assert_eq!(
                fs::read_to_string(f.repository.paths().units.join("fambuddy-agent.service"))
                    .unwrap(),
                "old unit"
            );
            assert!(f.repository.events.borrow().contains(&"rollback"));
        } else {
            let result = result.unwrap();
            assert!(result.backup.join("application/old-runtime").is_file());
            assert!(f
                .repository
                .paths()
                .application
                .join("bin/fambuddy-device")
                .is_file());
            let config = f
                .repository
                .json(&f.repository.paths().root.join("agent.json"))
                .unwrap();
            assert_eq!(config["credential_file"], "existing.token");
            assert_eq!(config["voice_feedback"], false);
            assert_eq!(config["webrtc"], false);
        }
    }
}

#[test]
fn staging_preserves_native_libraries_models_assets_and_executable_permissions() {
    let f = fixture();
    for (path, body) in [
        ("target/native/lib/libvosk.so", "native-library"),
        ("target/native/share/piper/data", "native-data"),
        ("target/device-display/index.html", "display"),
        ("devices/fambuddy/linux/scripts/admin/admin.sh", "admin"),
        (
            "devices/fambuddy/linux/desktop/fambuddy-display.desktop",
            "desktop",
        ),
    ] {
        let destination = f.options.repo.join(path);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(destination, body).unwrap();
    }
    let model = f
        .options
        .models
        .join(VOSK_ARTIFACTS[0].0)
        .join("am/final.mdl");
    fs::create_dir_all(model.parent().unwrap()).unwrap();
    fs::write(model, "recognizer").unwrap();
    let destination = f._temp.path().join("staged");
    f.repository
        .stage_application(&StageApplication {
            destination: destination.clone(),
            repo: f.options.repo.clone(),
            hub_binary: f.options.hub_binary.clone(),
            device_binary: f.options.device_binary.clone(),
            models: f.options.models.clone(),
            previous: None,
            owner: f.host.owner,
        })
        .unwrap();
    for (path, body) in [
        ("lib/libvosk.so", "native-library"),
        ("share/piper/data", "native-data"),
        ("display/index.html", "display"),
        ("bin/fambuddy-device", "device"),
    ] {
        assert_eq!(fs::read_to_string(destination.join(path)).unwrap(), body);
    }
    assert_eq!(
        fs::read_to_string(
            destination
                .join("models")
                .join(VOSK_ARTIFACTS[0].0)
                .join("am/final.mdl")
        )
        .unwrap(),
        "recognizer"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(destination.join("bin/fambuddy-device"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
    }
    assert!(f.repository.install_application(&destination).is_err());
    assert!(destination.is_dir());
    fs::remove_dir_all(f.options.repo.join("target/native")).unwrap();
    let replacement = f._temp.path().join("replacement");
    #[cfg(unix)]
    std::os::unix::fs::symlink("libvosk.so", destination.join("lib/libvosk.so.1")).unwrap();
    f.repository
        .stage_application(&StageApplication {
            destination: replacement.clone(),
            repo: f.options.repo.clone(),
            hub_binary: f.options.hub_binary.clone(),
            device_binary: f.options.device_binary.clone(),
            models: f.options.models.clone(),
            previous: Some(destination),
            owner: f.host.owner,
        })
        .unwrap();
    assert_eq!(
        fs::read_to_string(replacement.join("lib/libvosk.so")).unwrap(),
        "native-library"
    );
    assert_eq!(
        fs::read_to_string(replacement.join("display/fambuddy-display.desktop")).unwrap(),
        "desktop"
    );
    assert_eq!(
        fs::read_to_string(replacement.join("bin/fambuddy-admin")).unwrap(),
        "admin"
    );
}

#[test]
fn model_repository_hashes_real_bytes_and_reads_model_configuration() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("model");
    fs::write(&path, "abc").unwrap();
    assert_eq!(
        FileModelRepository.digest(&path).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    fs::write(&path, r#"{"audio":{"sample_rate":22050}}"#).unwrap();
    assert_eq!(
        FileModelRepository.model_json(&path).unwrap()["audio"]["sample_rate"],
        22050
    );
    fs::write(&path, "invalid").unwrap();
    assert!(FileModelRepository.model_json(&path).is_err());
    assert!(FileModelRepository
        .digest(&directory.path().join("missing"))
        .is_err());
}

#[test]
fn installation_repository_preserves_private_tls_and_handles_partial_unit_rollback() {
    let f = fixture();
    let repository = &f.repository.inner;
    for name in [
        "hub/server.key",
        "hub/server.crt",
        "hub/server.csr",
        "hub/server.ext",
        "ca.crt",
    ] {
        fs::write(repository.paths.root.join(name), "tls fixture").unwrap();
    }
    repository.finalize_tls(f.host.owner).unwrap();
    assert!(!repository.paths.root.join("hub/server.csr").exists());
    assert!(!repository.paths.root.join("hub/server.ext").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(repository.paths.root.join("hub/server.key"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(repository.paths.root.join("ca.crt"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        std::os::unix::fs::symlink(
            "agent/device.token",
            repository.paths.root.join("token-link"),
        )
        .unwrap();
    }
    assert!(repository.create_backup("../escape").is_err());
    let backup = repository.create_backup("abcd").unwrap();
    repository.backup_configuration(&backup).unwrap();
    #[cfg(unix)]
    {
        let link = repository.paths.root.join("token-link");
        fs::remove_file(&link).unwrap();
        fs::create_dir(&link).unwrap();
        fs::write(
            link.join("failed-upgrade-file"),
            "must be removed on rollback",
        )
        .unwrap();
    }
    let new_unit = repository.paths.units.join("new.service");
    let saved = repository
        .save_units(&backup, std::slice::from_ref(&new_unit))
        .unwrap();
    fs::write(&new_unit, "new").unwrap();
    let extra = repository.paths.root.join("introduced.json");
    fs::write(&extra, "new").unwrap();
    repository
        .rollback(
            &backup,
            false,
            &ConfigurationFiles::from([("introduced.json".into(), "new".into())]),
            &saved,
        )
        .unwrap();
    assert!(!new_unit.exists());
    assert!(!extra.exists());
    #[cfg(unix)]
    assert_eq!(
        fs::read_link(repository.paths.root.join("token-link")).unwrap(),
        Path::new("agent/device.token")
    );
    let models = f._temp.path().join("direct-models");
    repository.prepare(&models).unwrap();
    let stage = repository.create_stage(&models).unwrap();
    let artifact = stage.join("model.json");
    fs::write(&artifact, "{}").unwrap();
    assert!(ModelRepository::exists(repository, &artifact));
    assert_eq!(repository.digest(&artifact).unwrap().len(), 64);
    assert_eq!(repository.model_json(&artifact).unwrap(), json!({}));
    repository
        .promote(&artifact, &models.join("model.json"))
        .unwrap();
    repository.remove_stage(&stage).unwrap();
    assert!(repository
        .extract(&models.join("missing.zip"), &models, "missing")
        .is_err());
    #[cfg(all(target_os = "linux", feature = "linux"))]
    {
        let lock = repository.upgrade_lock().unwrap();
        assert!(repository.upgrade_lock().is_err());
        drop(lock);
        assert!(repository.upgrade_lock().is_ok());
    }
    #[cfg(not(all(target_os = "linux", feature = "linux")))]
    assert!(repository.upgrade_lock().is_err());
}

#[test]
fn partial_identity_blocks_reprovisioning_before_tls_or_credentials_are_replaced() {
    let f = fixture();
    let repository = &f.repository.inner;
    for name in ["hub.env", "hub/database.key", "agent/device.token"] {
        fs::remove_file(repository.paths.root.join(name)).unwrap();
    }
    assert!(repository.require_fresh().is_ok());
    for name in [
        "hub.env",
        "authority.key",
        "hub/database.key",
        "agent/device.token",
        "device.json",
    ] {
        let path = repository.paths.root.join(name);
        fs::write(&path, "partial-existing-identity").unwrap();
        assert!(repository.require_fresh().is_err(), "{name}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "partial-existing-identity"
        );
        fs::remove_file(path).unwrap();
    }
    let directory = repository.paths.root.join("nonregular");
    fs::create_dir(&directory).unwrap();
    assert!(repository.replace_private(&directory, b"new").is_err());
    let missing = repository.paths.root.join("missing");
    assert!(repository
        .require_existing(&missing, &f.options.device_binary)
        .is_err());
    fs::remove_dir_all(&repository.paths.application).unwrap();
    assert!(repository
        .require_existing(&f.options.hub_binary, &f.options.device_binary)
        .is_err());
    let staged = f._temp.path().join("new-application");
    fs::create_dir(&staged).unwrap();
    repository.install_application(&staged).unwrap();
    assert!(repository.paths.application.is_dir());
    #[cfg(unix)]
    {
        let fifo = f.options.repo.join("target/native/lib/unsafe-fifo");
        fs::create_dir_all(fifo.parent().unwrap()).unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());
        assert!(repository
            .stage_application(&StageApplication {
                destination: f._temp.path().join("unsafe-stage"),
                repo: f.options.repo.clone(),
                hub_binary: f.options.hub_binary.clone(),
                device_binary: f.options.device_binary.clone(),
                models: f.options.models.clone(),
                previous: None,
                owner: f.host.owner
            })
            .is_err());
    }
}

#[test]
fn installation_staging_failures_preserve_existing_runtime_and_exclusive_files() {
    let f = fixture();
    let repository = &f.repository.inner;
    for missing in ["hub", "device", "models"] {
        let mut plan = StageApplication {
            destination: f._temp.path().join(format!("stage-{missing}")),
            repo: f.options.repo.clone(),
            hub_binary: f.options.hub_binary.clone(),
            device_binary: f.options.device_binary.clone(),
            models: f.options.models.clone(),
            previous: None,
            owner: f.host.owner,
        };
        match missing {
            "hub" => plan.hub_binary = f._temp.path().join("missing-hub"),
            "device" => plan.device_binary = f._temp.path().join("missing-device"),
            _ => plan.models = f._temp.path().join("missing-models"),
        }
        assert!(repository.stage_application(&plan).is_err());
        assert!(repository.paths.application.join("old-runtime").is_file());
    }
    let backup = repository.create_backup("aabb").unwrap();
    assert!(repository.create_backup("aabb").is_err());
    assert!(repository
        .install_units(
            &f.options.repo,
            &[("missing.service".into(), "missing.source".into())]
        )
        .is_err());
    let blocked = repository.paths.root.join("hub.env/child");
    assert!(repository
        .private_file(&PrivateFile {
            path: blocked.clone(),
            body: b"must not write".to_vec(),
            owner: f.host.owner,
            mode: 0o600
        })
        .is_err());
    assert!(repository
        .replace_private(&blocked, b"must not replace")
        .is_err());
    assert!(repository
        .rollback(&backup, false, &ConfigurationFiles::new(), &[])
        .is_err());
    assert!(repository.finalize_tls(f.host.owner).is_err());
    repository.backup_configuration(&backup).unwrap();
    assert!(repository
        .swap_application(&backup, &f._temp.path().join("missing-stage"))
        .is_err());
    repository
        .rollback(&backup, false, &ConfigurationFiles::new(), &[])
        .unwrap();
    assert!(repository.paths.application.join("old-runtime").is_file());
    assert_eq!(
        fs::read_to_string(repository.paths.root.join("hub.env")).unwrap(),
        "FAMBUDDY_DATABASE=existing.db\nFAMBUDDY_APP_ORIGINS=https://old.example\n"
    );
    let missing_unit = repository.paths.units.join("missing-on-rollback.service");
    let units = repository
        .save_units(&backup, std::slice::from_ref(&missing_unit))
        .unwrap();
    repository
        .rollback(
            &backup,
            false,
            &ConfigurationFiles::from([("already-absent.json".into(), "unused".into())]),
            &units,
        )
        .unwrap();
    if f.host.owner.uid != 0 {
        assert!(repository
            .private_file(&PrivateFile {
                path: repository.paths.root.join("forbidden-owner"),
                body: b"private fixture".to_vec(),
                owner: Account { uid: 0, gid: 0 },
                mode: 0o600
            })
            .is_err());
        assert!(repository
            .stage_application(&StageApplication {
                destination: f._temp.path().join("forbidden-owner-stage"),
                repo: f.options.repo.clone(),
                hub_binary: f.options.hub_binary.clone(),
                device_binary: f.options.device_binary.clone(),
                models: f.options.models.clone(),
                previous: None,
                owner: Account { uid: 0, gid: 0 }
            })
            .is_err());
    }
}

#[test]
fn capture_camera_selection_preserves_other_settings_and_rejects_broad_device_access() {
    let directory = tempfile::tempdir().unwrap();
    let repository = fambuddy_device::repositories::configuration::FileConfigurationRepository;
    let root = directory.path();
    assert!(configuration::camera_configuration(&repository, root, None)
        .unwrap()
        .is_empty());
    assert!(configuration::camera_configuration(&repository, root, Some("/dev/video0")).is_err());
    fs::write(root.join("capture.json"), r#"{"microphone":"private"}"#).unwrap();
    assert!(configuration::camera_configuration(&repository, root, None)
        .unwrap()
        .is_empty());
    for value in ["/dev/video", "/dev/video0/../mem", "/dev/mem"] {
        assert!(configuration::camera_configuration(&repository, root, Some(value)).is_err());
    }
    let files =
        configuration::camera_configuration(&repository, root, Some("/dev/video2")).unwrap();
    let settings: serde_json::Value = serde_json::from_str(&files["capture.json"]).unwrap();
    assert_eq!(settings["microphone"], "private");
    assert_eq!(settings["camera_device"], "/dev/video2");
    assert!(files["camera-sandbox.conf"].contains("DeviceAllow=/dev/video2 rw"));
    fs::write(root.join("capture.json"), &files["capture.json"]).unwrap();
    assert_eq!(
        configuration::camera_configuration(&repository, root, None).unwrap(),
        files
    );
    let status = root.join("status");
    assert!(repository.status_record(&status).unwrap().is_none());
    assert!(repository.status_record(root).unwrap().is_none());
    fs::write(&status, " speaking\n").unwrap();
    assert_eq!(
        repository.status_record(&status).unwrap().unwrap().0,
        "speaking"
    );
    fs::write(&status, [255]).unwrap();
    assert!(repository.status_record(&status).is_err());
    #[cfg(unix)]
    {
        let loop_path = root.join("loop");
        std::os::unix::fs::symlink("loop", &loop_path).unwrap();
        assert!(repository.status_record(&loop_path).is_err());
    }
}

#[cfg(all(target_os = "linux", feature = "linux"))]
#[test]
fn model_zip_extraction_is_atomic_and_confines_entries_to_expected_model() {
    use std::io::Write;
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zip");
    for (entry, accepted) in [
        ("model/am/final.mdl", true),
        ("../escaped", false),
        ("other/model", false),
    ] {
        let output = directory
            .path()
            .join(if accepted { "valid" } else { "invalid" });
        fs::create_dir_all(&output).unwrap();
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        if accepted {
            zip.add_directory("model/am/", zip::write::SimpleFileOptions::default())
                .unwrap();
        }
        zip.start_file(entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"model bytes").unwrap();
        zip.finish().unwrap();
        let result = FileModelRepository.extract(&archive, &output, "model");
        assert_eq!(result.is_ok(), accepted);
        if accepted {
            assert_eq!(
                fs::read(output.join("model/am/final.mdl")).unwrap(),
                b"model bytes"
            );
            assert!(FileModelRepository
                .extract(&archive, &output, "model")
                .is_err());
        } else {
            assert!(!output.join("model").exists());
        }
        assert!(!directory.path().join("escaped").exists());
    }
    let symlinks = directory.path().join("symlinks");
    fs::create_dir(&symlinks).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    zip.add_symlink(
        "model/link",
        "/etc/passwd",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.finish().unwrap();
    assert!(FileModelRepository
        .extract(&archive, &symlinks, "model")
        .is_err());
    assert_eq!(fs::read_dir(&symlinks).unwrap().count(), 0);
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    zip.start_file("model/oversized", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"tiny payload").unwrap();
    zip.finish().unwrap();
    let mut bytes = fs::read(&archive).unwrap();
    let central = bytes
        .windows(4)
        .position(|part| part == b"PK\x01\x02")
        .unwrap();
    bytes[central + 24..central + 28].copy_from_slice(&2_147_483_649u32.to_le_bytes());
    fs::write(&archive, bytes).unwrap();
    assert!(FileModelRepository
        .extract(&archive, &symlinks, "model")
        .is_err());
    assert_eq!(fs::read_dir(&symlinks).unwrap().count(), 0);
    fs::write(&archive, "not a zip").unwrap();
    assert!(FileModelRepository
        .extract(&archive, &symlinks, "model")
        .is_err());
    assert_eq!(fs::read_dir(&symlinks).unwrap().count(), 0);
}

#[cfg(all(target_os = "linux", feature = "linux"))]
#[test]
fn linux_host_bounds_subprocess_lifetime_output_and_private_input() {
    use fambuddy_device::adapters::linux::provision::LinuxDeploymentHost;
    let host = LinuxDeploymentHost;
    let directory = tempfile::tempdir().unwrap();
    let mut command = CommandSpec::new("sh")
        .arg("-c")
        .arg("cat; printf error >&2");
    command.stdin = Some(b"private input".to_vec());
    command.cwd = Some(directory.path().to_owned());
    let output = host.run(&command).unwrap();
    assert_eq!(output.stdout, b"private input");
    assert_eq!(output.stderr, b"error");
    assert!(host
        .run(&CommandSpec::new("sh").arg("-c").arg("exit 7"))
        .is_err());
    assert!(
        !host
            .run(&CommandSpec::new("sh").arg("-c").arg("exit 7").unchecked())
            .unwrap()
            .success
    );
    let start = std::time::Instant::now();
    let mut timeout = CommandSpec::new("sh").arg("-c").arg("sleep 5");
    timeout.timeout = Duration::from_millis(30);
    assert!(host.run(&timeout).is_err());
    assert!(start.elapsed() < Duration::from_secs(2));
    let start = std::time::Instant::now();
    host.run(&CommandSpec::new("sh").arg("-c").arg("sleep 5 & exit 0"))
        .unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(host
        .run(
            &CommandSpec::new("head")
                .arg("-c")
                .arg("262145")
                .arg("/dev/zero")
        )
        .is_err());
    assert_eq!(host.account("root").unwrap().uid, 0);
    assert!(host.account("fambuddy-no-such-test-account").is_err());
    assert!(!host
        .resolve("localhost", 443, Transport::Tcp)
        .unwrap()
        .is_empty());
    assert!(host.available("sh"));
    assert!(!host.available("fambuddy-no-such-test-program"));
    assert_ne!(host.random_key().unwrap(), host.random_key().unwrap());
    assert_eq!(host.effective_uid(), unsafe { libc::geteuid() });
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    fambuddy_device::adapters::linux::provision::tcp_probe(
        "127.0.0.1",
        listener.local_addr().unwrap().port(),
    )
    .unwrap();
    assert!(fambuddy_device::adapters::linux::provision::tcp_probe("not-an-ip", 1).is_err());
    use fambuddy_device::adapters::linux::provision as adapter;
    assert!(adapter::voice_model(directory.path(), false).is_err());
    assert!(adapter::voice_model(Path::new("/proc/fambuddy-test-no-models"), true).is_err());
    assert!(adapter::install_models(Path::new("/proc/fambuddy-test-no-models")).is_err());
    // The VM runs tests as its unprivileged desktop user. Never exercise
    // default-path administrative wrappers as root on a real installation.
    if host.effective_uid() != 0 {
        let options = ProvisionOptions {
            interface: None,
            address: "10.0.0.2".into(),
            lan: "10.0.0.0/24".into(),
            hostname: "buddy.local".into(),
            app_origin: "https://parent.example".into(),
            media: MediaOptions::default(),
            hardware: None,
            role: None,
        };
        assert!(adapter::provision(&options).is_err());
        assert!(adapter::install_system(directory.path(), &options).is_err());
        assert!(adapter::verify_installation().is_err());
        assert!(adapter::install_firewall(
            &["10.0.0.0/24".into()],
            &["1.1.1.1".parse().unwrap()],
            &directory.path().join("rules")
        )
        .is_err());
        assert!(adapter::upgrade(&fixture().options).is_err());
    }
}

#[cfg(all(target_os = "linux", feature = "linux"))]
#[test]
fn native_indicator_process_restores_led_off_on_signal_and_io_failure() {
    const CHILD_ROOT: &str = "FAMBUDDY_TEST_INDICATOR_ROOT";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let root = PathBuf::from(root);
        fambuddy_device::adapters::linux::indicator::run(&root.join("status"), &root.join("led"))
            .unwrap();
        return;
    }
    for state in ["local-listening", "live-talk"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir(root.join("led")).unwrap();
        fs::write(root.join("status"), state).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("native_indicator_process_restores_led_off_on_signal_and_io_failure")
            .env(CHILD_ROOT, root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while fs::read(root.join("led/brightness")).ok().as_deref() != Some(b"1") {
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                panic!("Indicator never illuminated for {state}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read(root.join("led/trigger")).unwrap(), b"none");
        std::thread::sleep(Duration::from_millis(350));
        unsafe {
            libc::kill(child.id() as i32, libc::SIGTERM);
        }
        while child.try_wait().unwrap().is_none() {
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                panic!("Indicator did not stop after signal");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read(root.join("led/brightness")).unwrap(), b"0");
    }
    let directory = tempfile::tempdir().unwrap();
    assert!(fambuddy_device::adapters::linux::indicator::run(
        &directory.path().join("status"),
        &directory.path().join("missing-led")
    )
    .is_err());
}

#[test]
fn fresh_native_install_keeps_capture_off_and_second_provision_cannot_replace_identity() {
    let f = fixture();
    fs::remove_dir_all(&f.repository.paths().root).unwrap();
    for directory in ["hub", "agent"] {
        fs::create_dir_all(f.repository.paths().root.join(directory)).unwrap();
    }
    fs::remove_dir_all(&f.repository.paths().application).unwrap();
    fs::create_dir(&f.repository.paths().application).unwrap();
    let repo = &f.options.repo;
    fs::create_dir_all(repo.join("models/voice")).unwrap();
    fs::create_dir_all(repo.join("target/release")).unwrap();
    for (name, _) in VOICE_ARTIFACTS {
        fs::copy(
            f.options.models.join(name),
            repo.join("models/voice").join(name),
        )
        .unwrap();
    }
    for (source, name) in [
        (&f.options.hub_binary, "fambuddy-hub"),
        (&f.options.device_binary, "fambuddy-device"),
    ] {
        fs::copy(source, repo.join("target/release").join(name)).unwrap();
    }
    fs::write(
        repo.join("devices/fambuddy/linux/systemd/fambuddy-firewall.service"),
        "firewall",
    )
    .unwrap();
    let options = ProvisionOptions {
        interface: None,
        address: "10.0.0.2".into(),
        lan: "10.0.0.0/24".into(),
        hostname: "buddy.local".into(),
        app_origin: "https://parent.example".into(),
        media: MediaOptions {
            relay_origin: Some("https://relay.example".into()),
            turn_urls: Some(vec!["turn:relay.example".into()]),
            camera_device: None,
        },
        hardware: None,
        role: None,
    };
    provision::install_system(&f.repository, &f.host, repo, &options).unwrap();
    assert!(f.repository.events.borrow().contains(&"tls"));
    assert!(f
        .repository
        .paths()
        .units
        .join("fambuddy-firewall.service")
        .is_file());
    assert!(!f
        .repository
        .paths()
        .units
        .join("fambuddy-capture.service")
        .exists());
    let settings: serde_json::Value = serde_json::from_slice(
        &f.repository
            .writes
            .borrow()
            .iter()
            .find(|file| file.path.ends_with("agent.json"))
            .unwrap()
            .body,
    )
    .unwrap();
    assert_eq!(settings["display_enabled"], false);
    assert_eq!(settings["turn_urls"], json!(["turn:relay.example"]));
    assert!(provision::provision(&f.repository, &f.host, &options).is_err());
    assert!(
        f.host
            .commands
            .borrow()
            .iter()
            .filter(|command| command.program == "openssl")
            .count()
            == 3
    );
    assert!(!f.host.commands.borrow().iter().any(|command| command
        .args
        .iter()
        .any(|argument| argument == "fambuddy-capture.service")));
}

#[test]
fn provisioning_rejects_untrusted_hostnames_network_addresses_and_unprivileged_callers() {
    let f = fixture();
    let mut options = ProvisionOptions {
        interface: None,
        address: "10.0.0.2".into(),
        lan: "10.0.0.0/24".into(),
        hostname: "buddy.local".into(),
        app_origin: "https://parent.example".into(),
        media: MediaOptions::default(),
        hardware: None,
        role: None,
    };
    f.host.root.set(false);
    assert!(provision::provision(&f.repository, &f.host, &options).is_err());
    assert!(provision::install_system(&f.repository, &f.host, &f.options.repo, &options).is_err());
    f.host.root.set(true);
    for hostname in ["untrusted.example", "bad name.local"] {
        options.hostname = hostname.into();
        assert!(provision::provision(&f.repository, &f.host, &options).is_err());
    }
    options.hostname = "buddy.local".into();
    for address in ["10.0.1.2", "::1", "invalid"] {
        options.address = address.into();
        assert!(provision::provision(&f.repository, &f.host, &options).is_err());
    }
    options.address = "10.0.0.2".into();
    for path in ["hub.env", "hub/database.key", "agent/device.token"] {
        fs::remove_file(f.repository.paths().root.join(path)).unwrap();
    }
    f.host.public.set(false);
    assert!(provision::provision(&f.repository, &f.host, &options).is_err());
    assert!(f.repository.writes.borrow().is_empty());
    f.host.public.set(true);
    options.app_origin = "http://parent.example".into();
    assert!(provision::provision(&f.repository, &f.host, &options).is_err());
    assert!(f.repository.writes.borrow().is_empty());
    options.app_origin = "https://parent.example".into();
    options.media.relay_origin = Some("https://relay.example:444".into());
    assert!(provision::provision(&f.repository, &f.host, &options).is_err());
    assert!(f.repository.writes.borrow().is_empty());
    options.media.relay_origin = None;
    options.media.turn_urls = Some(vec![]);
    options.hostname = "buddy-home.local".into();
    fs::remove_dir_all(&f.repository.paths().root).unwrap();
    for directory in ["hub", "agent"] {
        fs::create_dir_all(f.repository.paths().root.join(directory)).unwrap();
    }
    provision::provision(&f.repository, &f.host, &options).unwrap();
    assert!(f.repository.events.borrow().contains(&"tls"));
    let settings: serde_json::Value = serde_json::from_slice(
        &f.repository
            .writes
            .borrow()
            .iter()
            .find(|file| file.path.ends_with("agent.json"))
            .unwrap()
            .body,
    )
    .unwrap();
    assert_eq!(settings["turn_urls"], json!([]));
}

#[test]
fn provisioning_native_command_failures_never_initialize_credentials() {
    for (program, argument) in [("nft", "--check"), ("openssl", "req"), ("runuser", "-u")] {
        let f = fixture();
        fs::remove_dir_all(&f.repository.paths().root).unwrap();
        for directory in ["hub", "agent"] {
            fs::create_dir_all(f.repository.paths().root.join(directory)).unwrap();
        }
        let options = ProvisionOptions {
            interface: None,
            address: "10.0.0.2".into(),
            lan: "10.0.0.0/24".into(),
            hostname: "buddy.local".into(),
            app_origin: "https://parent.example".into(),
            media: MediaOptions::default(),
            hardware: None,
            role: None,
        };
        *f.host.fail.borrow_mut() = Some((program.into(), argument.into()));
        assert!(provision::provision(&f.repository, &f.host, &options).is_err());
        assert!(!f
            .repository
            .writes
            .borrow()
            .iter()
            .any(|file| file.path.ends_with("agent/device.token")));
    }
}
#[test]
fn upgrade_preflight_refuses_live_capture_unmuted_or_missing_enabled_display_before_backup() {
    for case in 0..4 {
        let f = fixture();
        match case {
            0 => f.host.capture_active.set(true),
            1 => f.host.muted.set(false),
            2 => f.host.root.set(false),
            _ => {
                fs::write(
                    f.repository.paths().root.join("agent.json"),
                    serde_json::to_vec(
                        &json!({"display_enabled":true,"display_uid":1000,"capture_uid":103}),
                    )
                    .unwrap(),
                )
                .unwrap();
            }
        }
        assert!(upgrade::upgrade(&f.repository, &f.host, &f.options).is_err());
        assert!(!f.repository.events.borrow().contains(&"backup"));
    }
}

#[test]
fn upgrade_preserves_optional_capture_units_camera_and_explicit_media_configuration() {
    let mut f = fixture();
    fs::write(
        f.repository.paths().root.join("capture.json"),
        r#"{"microphone":"retained","camera_device":"/dev/video0"}"#,
    )
    .unwrap();
    fs::write(
        f.repository.paths().root.join("agent.json"),
        r#"{"display_enabled":true,"display_uid":104,"turn_urls":["turn:prior.example"]}"#,
    )
    .unwrap();
    for path in [
        "target/device-display/index.html",
        "devices/fambuddy/linux/systemd/fambuddy-capture.service",
        "devices/fambuddy/raspberry-pi/fambuddy-indicator.service",
    ] {
        let path = f.options.repo.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "retained").unwrap();
    }
    for unit in ["fambuddy-capture.service", "fambuddy-indicator.service"] {
        fs::write(f.repository.paths().units.join(unit), "old optional unit").unwrap();
    }
    f.options.media.relay_origin = Some("https://relay.example".into());
    f.options.media.turn_urls = Some(vec!["turns:turn.example".into()]);
    f.options.media.camera_device = Some("/dev/video2".into());
    f.host.available.set(false);
    assert!(upgrade::upgrade(&f.repository, &f.host, &f.options).is_err());
    assert!(!f.repository.events.borrow().contains(&"backup"));
    f.host.available.set(true);
    f.host.core_active.set(false);
    assert!(upgrade::upgrade(&f.repository, &f.host, &f.options).is_err());
    assert!(f
        .repository
        .paths()
        .application
        .join("old-runtime")
        .is_file());
    f.host.core_active.set(true);
    upgrade::upgrade(&f.repository, &f.host, &f.options).unwrap();
    assert!(fs::read_to_string(
        f.repository
            .paths()
            .units
            .join("fambuddy-capture.service.d/camera.conf")
    )
    .unwrap()
    .contains("DeviceAllow=/dev/video2 rw"));
    let config = f
        .repository
        .json(&f.repository.paths().root.join("capture.json"))
        .unwrap();
    assert_eq!(config["microphone"], "retained");
    assert_eq!(config["camera_device"], "/dev/video2");
    let settings = f
        .repository
        .json(&f.repository.paths().root.join("agent.json"))
        .unwrap();
    assert_eq!(settings["voice_feedback"], true);
    assert_eq!(settings["display_enabled"], true);
    assert_eq!(settings["turn_urls"], json!(["turns:turn.example"]));
}
#[test]
fn model_checksums_gate_promotions_extraction_and_failed_downloads_clean_staging() {
    let f = fixture();
    assert!(models::validate_voice(&f.repository, &f.options.models).is_ok());
    f.repository.sample_rate.set(16000);
    assert!(models::validate_voice(&f.repository, &f.options.models).is_err());
    f.repository.sample_rate.set(22050);
    assert!(models::download_voice(&f.repository, &f.host, &f.options.models).is_ok());
    f.repository.bad_hash.set(true);
    assert!(models::validate_voice(&f.repository, &f.options.models).is_err());
    let empty = f._temp.path().join("download");
    assert!(models::download_voice(&f.repository, &f.host, &empty).is_err());
    assert!(!f.repository.events.borrow().contains(&"promote"));
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
    f.repository.bad_hash.set(false);
    assert!(models::download_voice(&f.repository, &f.host, &empty).is_ok());
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 2);
    let vosk = f._temp.path().join("vosk");
    assert_eq!(
        models::install_models(&f.repository, &f.host, &vosk)
            .unwrap()
            .len(),
        2
    );
    assert!(f.repository.events.borrow().contains(&"extract"));
    assert!(models::install_models(&f.repository, &f.host, &vosk).is_err());
    f.repository.bad_hash.set(true);
    assert!(models::install_models(&f.repository, &f.host, &vosk).is_err());
    assert!(models::install_models(
        &f.repository,
        &f.host,
        &f._temp.path().join("corrupt-download")
    )
    .is_err());
    f.repository.bad_hash.set(false);
    *f.host.fail.borrow_mut() = Some(("curl".into(), "--fail".into()));
    assert!(models::download_voice(
        &f.repository,
        &f.host,
        &f._temp.path().join("network-failure")
    )
    .is_err());
}
#[test]
fn private_repository_is_exclusive_and_atomic_replacement_preserves_mode_and_stale_temp() {
    let f = fixture();
    let path = f.repository.paths().root.join("private");
    let file = PrivateFile {
        path: path.clone(),
        body: b"old".to_vec(),
        owner: f.host.owner,
        mode: 0o600,
    };
    f.repository.inner.private_file(&file).unwrap();
    assert!(f.repository.inner.private_file(&file).is_err());
    f.repository.inner.replace_private(&path, b"new").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let staged = path.with_file_name("private.upgrade-new");
    fs::write(&staged, b"other writer").unwrap();
    assert!(f.repository.inner.replace_private(&path, b"bad").is_err());
    assert_eq!(fs::read(&staged).unwrap(), b"other writer");
    assert_eq!(fs::read(&path).unwrap(), b"new");
}
#[test]
fn indicator_fails_off_after_four_seconds_and_only_live_modes_blink() {
    let now = SystemTime::now();
    assert_eq!(verification::indicator_pattern(None, now), (false, false));
    assert_eq!(
        verification::indicator_pattern(Some(("speaking", now - Duration::from_secs(4))), now),
        (false, false)
    );
    assert_eq!(
        verification::indicator_pattern(Some(("local-listening", now)), now),
        (true, false)
    );
    assert_eq!(
        verification::indicator_pattern(Some(("live-talk", now)), now),
        (true, true)
    );
    assert_eq!(
        verification::indicator_pattern(Some(("unknown", now)), now),
        (false, false)
    );
}
#[test]
fn identity_keeps_tokens_in_private_agent_file_not_public_identity_or_process_arguments() {
    let f = fixture();
    fs::remove_file(f.repository.paths().root.join("hub.env")).unwrap();
    let options = ProvisionOptions {
        interface: None,
        address: "10.0.0.2".into(),
        lan: "10.0.0.0/24".into(),
        hostname: "buddy.local".into(),
        app_origin: "https://parent.example".into(),
        media: MediaOptions {
            relay_origin: Some("https://relay.example".into()),
            turn_urls: Some(vec!["turn:relay.example:3478?transport=udp".into()]),
            camera_device: None,
        },
        hardware: None,
        role: None,
    };
    identity::initialize(&f.repository, &f.host, &options, &accounts()).unwrap();
    let writes = f.repository.writes.borrow();
    let token = writes
        .iter()
        .find(|f| f.path.ends_with("device.token"))
        .unwrap();
    assert_eq!(token.body, b"private-device-token");
    assert_eq!(token.owner.uid, 102);
    let public = writes
        .iter()
        .find(|f| f.path.ends_with("device.json"))
        .unwrap();
    assert!(!String::from_utf8_lossy(&public.body).contains("credential"));
    assert!(f
        .host
        .commands
        .borrow()
        .iter()
        .flat_map(|c| c.args.iter())
        .all(|arg| !arg.contains("private-device-token")));
    let key = writes
        .iter()
        .find(|f| f.path.ends_with("database.key"))
        .unwrap();
    assert_eq!(key.body, [7; 32]);
    assert_eq!(key.owner.uid, 101);
}

#[test]
fn an_older_release_without_native_libraries_keeps_the_installed_ones_and_its_units() {
    let f = fixture();
    let native = f.options.repo.join("target/native");
    fs::remove_dir_all(&native).unwrap();
    fs::create_dir_all(native.join("share/fambuddy/units")).unwrap();
    fs::write(
        native.join("share/fambuddy/units/fambuddy-capture.service"),
        "unit",
    )
    .unwrap();
    let previous = f.repository.paths().application.clone();
    for (name, body) in [
        ("lib/libpiper.so", "installed piper"),
        ("lib/libvosk.so", "installed vosk"),
        ("share/espeak-ng-data/phontab", "installed data"),
    ] {
        fs::create_dir_all(previous.join(name).parent().unwrap()).unwrap();
        fs::write(previous.join(name), body).unwrap();
    }
    let staged = f._temp.path().join("staged");
    f.repository
        .stage_application(&StageApplication {
            destination: staged.clone(),
            repo: f.options.repo.clone(),
            hub_binary: f.options.hub_binary.clone(),
            device_binary: f.options.device_binary.clone(),
            models: f.options.models.clone(),
            previous: Some(previous),
            owner: f.host.owner,
        })
        .unwrap();
    assert_eq!(
        fs::read_to_string(staged.join("lib/libpiper.so")).unwrap(),
        "installed piper"
    );
    assert_eq!(
        fs::read_to_string(staged.join("share/espeak-ng-data/phontab")).unwrap(),
        "installed data"
    );
    assert_eq!(
        fs::read_to_string(staged.join("share/fambuddy/units/fambuddy-capture.service")).unwrap(),
        "unit"
    );
}

#[test]
fn missing_native_bundle_fails_before_identity_or_service_downtime() {
    for asset in ["lib/libpiper.so", "lib/libvosk.so", "share/espeak-ng-data"] {
        let f = fixture();
        let path = f.options.repo.join("target/native").join(asset);
        if path.is_dir() {
            fs::remove_dir_all(path).unwrap();
        } else {
            fs::remove_file(path).unwrap();
        }
        assert!(upgrade::upgrade(&f.repository, &f.host, &f.options).is_err());
        assert!(!f
            .host
            .commands
            .borrow()
            .iter()
            .any(|command| command.program == "systemctl"
                && command.args.first().is_some_and(|arg| arg == "stop")));
        assert_eq!(
            fs::read(f.repository.paths().root.join("hub/database.key")).unwrap(),
            [9; 32]
        );
    }
}
#[cfg(unix)]
#[test]
fn model_publication_rejects_nested_links_and_failed_filesystem_operations() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("missing");
    let destination = root.path().join("published");
    assert!(FileModelRepository.promote(&missing, &destination).is_err());
    assert!(FileModelRepository.digest(&missing).is_err());
    assert!(FileModelRepository.model_json(&missing).is_err());
    assert!(!destination.exists());

    let private = root.path().join("private");
    fs::write(&private, b"unrelated private content").unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(FileModelRepository.prepare(&private).is_err());
    assert!(FileModelRepository.create_stage(&private).is_err());
    let stage = root.path().join("stage");
    fs::create_dir(&stage).unwrap();
    symlink(&private, stage.join("nested-link")).unwrap();
    assert!(FileModelRepository.promote(&stage, &destination).is_err());
    assert!(!destination.exists());
    assert_eq!(fs::read(&private).unwrap(), b"unrelated private content");
    assert_eq!(
        fs::metadata(&private).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let artifact = root.path().join("artifact");
    fs::write(&artifact, b"model").unwrap();
    assert!(FileModelRepository
        .promote(&artifact, &missing.join("model"))
        .is_err());
    assert_eq!(fs::read(&artifact).unwrap(), b"model");
}

#[cfg(unix)]
#[test]
fn model_published_permissions_under_restrictive_umask() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    if std::env::var_os("FAMBUDDY_TEST_MODEL_UMASK").is_none() {
        let output=std::process::Command::new("sh").args(["-c","umask 077; exec \"$1\" --exact model_published_permissions_under_restrictive_umask","model-test"]).arg(std::env::current_exe().unwrap()).env("FAMBUDDY_TEST_MODEL_UMASK","1").output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let models = root.path().join("models");
    FileModelRepository.prepare(&models).unwrap();
    let unrelated = models.join("unrelated-private");
    fs::write(&unrelated, "unchanged").unwrap();
    FileModelRepository.prepare(&models).unwrap();
    assert_eq!(
        fs::metadata(&unrelated).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let stage = FileModelRepository.create_stage(&models).unwrap();
    let source = stage.join("voice.onnx");
    fs::write(&source, "public model").unwrap();
    FileModelRepository
        .promote(&source, &models.join("voice.onnx"))
        .unwrap();
    for path in [&models, &stage] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    assert_eq!(
        fs::metadata(models.join("voice.onnx"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    let link = stage.join("link");
    symlink(&unrelated, &link).unwrap();
    assert!(FileModelRepository
        .promote(&link, &models.join("must-not-publish"))
        .is_err());
    #[cfg(all(target_os = "linux", feature = "linux"))]
    {
        use std::io::Write;
        let archive = models.join("archive.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        zip.add_directory(
            "model/nested/",
            zip::write::SimpleFileOptions::default().unix_permissions(0o700),
        )
        .unwrap();
        zip.start_file(
            "model/nested/data",
            zip::write::SimpleFileOptions::default().unix_permissions(0o600),
        )
        .unwrap();
        zip.write_all(b"public").unwrap();
        zip.finish().unwrap();
        FileModelRepository
            .extract(&archive, &models, "model")
            .unwrap();
        for name in ["model", "model/nested"] {
            assert_eq!(
                fs::metadata(models.join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o755
            );
        }
        assert_eq!(
            fs::metadata(models.join("model/nested/data"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
    }
}

fn automatic_options() -> ProvisionOptions {
    ProvisionOptions {
        interface: None,
        address: String::new(),
        lan: String::new(),
        hostname: String::new(),
        app_origin: "https://parent.example".into(),
        media: MediaOptions::default(),
        hardware: None,
        role: None,
    }
}
fn network_host(f: &Fixture, interfaces: serde_json::Value) {
    *f.host.network.borrow_mut() = [
        (
            "ip:-json".into(),
            serde_json::to_vec(&json!([{"dev":"eth0"},{"dev":"wlan0"}])).unwrap(),
        ),
        (
            "ip:-details".into(),
            serde_json::to_vec(&interfaces).unwrap(),
        ),
        ("hostname:--short".into(), b"kitchen-buddy\n".to_vec()),
    ]
    .into_iter()
    .collect();
}
fn lan_interface(name: &str, address: &str) -> serde_json::Value {
    json!({"ifname":name,"link_type":"ether","addr_info":[{"local":address,"prefixlen":24,"scope":"global"}]})
}
#[test]
fn fresh_network_detection_selects_private_active_lan_and_machine_hostname() {
    use fambuddy_device::application::services::deployment::network;
    let f = fixture();
    network_host(
        &f,
        json!([
            lan_interface("eth0", "192.168.42.17"),
            lan_interface("docker0", "172.17.0.1"),
            lan_interface("wlan0", "8.8.8.8")
        ]),
    );
    let resolved = network::provision(&f.host, &automatic_options()).unwrap();
    assert_eq!(resolved.address, "192.168.42.17");
    assert_eq!(resolved.lan, "192.168.42.0/24");
    assert_eq!(resolved.hostname, "kitchen-buddy.local");
    network_host(
        &f,
        json!([
            lan_interface("eth0", "192.168.42.17"),
            lan_interface("wlan0", "10.2.3.7")
        ]),
    );
    f.host.selection.set(1);
    assert_eq!(
        network::provision(&f.host, &automatic_options())
            .unwrap()
            .lan,
        "10.2.3.0/24"
    );
    f.host.selection.set(99);
    assert!(network::provision(&f.host, &automatic_options()).is_err());
    let mut options = automatic_options();
    options.interface = Some("wlan0".into());
    options.hostname = "custom.local".into();
    assert_eq!(
        network::provision(&f.host, &options).unwrap().address,
        "10.2.3.7"
    );
    options.address = "10.2.3.7".into();
    options.lan = "10.2.3.0/24".into();
    f.host.network.borrow_mut().clear();
    assert!(network::provision(&f.host, &options).is_ok());
    assert!(f.host.commands.borrow().last().is_some());
}
#[test]
fn automatic_network_detection_rejects_missing_invalid_and_ambiguous_inputs() {
    use fambuddy_device::application::services::deployment::network;
    let f = fixture();
    for interfaces in [
        json!([]),
        json!([lan_interface("tun0", "10.2.3.7")]),
        json!([{"ifname":"eth0","link_type":"ether","linkinfo":{"info_kind":"bridge"},"addr_info":[]}]),
        json!([{"ifname":"eth0","link_type":"ether","addr_info":[{"local":"192.168.0.1","prefixlen":24,"scope":"host"}]}]),
    ] {
        network_host(&f, interfaces);
        assert!(network::provision(&f.host, &automatic_options()).is_err());
    }
    network_host(&f, json!([lan_interface("eth0", "192.168.42.17")]));
    for (address, lan) in [("192.168.42.18", ""), ("", "192.168.43.0/24")] {
        let mut options = automatic_options();
        options.address = address.into();
        options.lan = lan.into();
        assert!(network::provision(&f.host, &options).is_err());
    }
    for name in [b"".to_vec(), b"bad.name".to_vec(), vec![255]] {
        f.host
            .network
            .borrow_mut()
            .insert("hostname:--short".into(), name);
        assert!(network::provision(&f.host, &automatic_options()).is_err());
    }
    network_host(&f, json!([lan_interface("eth0", "invalid")]));
    assert!(network::provision(&f.host, &automatic_options()).is_err());
    f.host
        .network
        .borrow_mut()
        .insert("ip:-json".into(), b"not json".to_vec());
    assert!(network::provision(&f.host, &automatic_options()).is_err());
}
#[test]
fn upgrade_reuses_installed_settings_without_discovering_or_widening_networks() {
    use fambuddy_device::application::services::deployment::network;
    let mut f = fixture();
    fs::write(
        f.repository.paths().root.join("media-sandbox.conf"),
        "[Service]\nIPAddressAllow=10.42.0.0/24 fc00::/64 224.0.0.251/32 ff02::fb/128 1.1.1.1\n",
    )
    .unwrap();
    f.options.app_origin.clear();
    f.options.networks.clear();
    let resolved = network::upgrade(&f.repository, &f.options).unwrap();
    assert_eq!(resolved.app_origin, "https://old.example");
    assert_eq!(resolved.networks, vec!["10.42.0.0/24", "fc00::/64"]);
    assert!(f.host.commands.borrow().is_empty());
    for body in ["[Service]\n", "IPAddressAllow=0.0.0.0/0 1.1.1.1\n"] {
        fs::write(f.repository.paths().root.join("media-sandbox.conf"), body).unwrap();
        assert!(network::upgrade(&f.repository, &f.options).is_err());
    }
    fs::write(f.repository.paths().root.join("hub.env"), "OTHER=value\n").unwrap();
    assert!(network::upgrade(&f.repository, &f.options).is_err());
    f.options.app_origin = "http://insecure.example".into();
    assert!(network::upgrade(&f.repository, &f.options).is_err());
}
#[test]
fn network_prompt_accepts_only_displayed_numbers() {
    use fambuddy_device::cli::network::select;
    let choices = vec!["Ethernet".into(), "Wi-Fi".into()];
    let mut out = vec![];
    assert_eq!(
        select(&mut std::io::Cursor::new(b"2\n"), &mut out, &choices).unwrap(),
        1
    );
    assert!(String::from_utf8(out).unwrap().contains("2. Wi-Fi"));
    for input in ["0\n", "3\n", "no\n", ""] {
        assert!(select(&mut std::io::Cursor::new(input), &mut vec![], &choices).is_err());
    }
}

#[test]
fn network_failure_precedes_application_staging_and_allows_retry() {
    let f = fixture();
    for name in ["hub.env", "hub/database.key", "agent/device.token"] {
        fs::remove_file(f.repository.paths().root.join(name)).unwrap();
    }
    network_host(&f, json!([]));
    let before = fs::read(f.repository.paths().application.join("old-runtime")).unwrap();
    let error = provision::install_system(
        &f.repository,
        &f.host,
        &f.options.repo,
        &automatic_options(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("No active private LAN"), "{error}");
    assert!(f.repository.events.borrow().is_empty());
    assert_eq!(
        fs::read(f.repository.paths().application.join("old-runtime")).unwrap(),
        before
    );
    network_host(&f, json!([lan_interface("eth0", "192.168.42.17")]));
    // Network preflight now succeeds; the unrelated model preflight is next.
    let error = provision::install_system(
        &f.repository,
        &f.host,
        &f.options.repo,
        &automatic_options(),
    )
    .unwrap_err()
    .to_string();
    assert!(!error.contains("No active private LAN"), "{error}");
}

#[test]
fn network_prompt_propagates_terminal_read_write_and_flush_failures() {
    use fambuddy_device::cli::network::select;
    use std::io::{self, Write};
    struct Terminal {
        remaining: usize,
        flush_fails: bool,
    }
    impl Write for Terminal {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.remaining == 0 {
                return Err(io::Error::other("terminal write failed"));
            }
            let count = bytes.len().min(self.remaining);
            self.remaining -= count;
            Ok(count)
        }
        fn flush(&mut self) -> io::Result<()> {
            if self.flush_fails {
                Err(io::Error::other("terminal flush failed"))
            } else {
                Ok(())
            }
        }
    }
    let choices = vec!["Ethernet".into()];
    for remaining in [0, 52, 70] {
        assert!(select(
            &mut std::io::Cursor::new(b"1\n"),
            &mut Terminal {
                remaining,
                flush_fails: false
            },
            &choices
        )
        .is_err());
    }
    assert!(select(
        &mut std::io::Cursor::new(b"1\n"),
        &mut Terminal {
            remaining: usize::MAX,
            flush_fails: true
        },
        &choices
    )
    .is_err());
    struct FailedRead;
    impl io::Read for FailedRead {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("terminal read failed"))
        }
    }
    assert!(select(&mut io::BufReader::new(FailedRead), &mut vec![], &choices).is_err());
}
#[test]
fn vendors_that_cannot_be_pinned_safely_stay_blocked_without_failing_setup() {
    let f = fixture();
    let mut hosts = "127.0.0.1 localhost\n203.0.113.9 api.x.ai\n".to_owned();
    f.host.public.set(false);
    configuration::pin_providers(&f.host, &mut hosts);
    // A private answer removes even an earlier pin, so the hub cannot reach it.
    assert!(!hosts.contains("api.x.ai"));
    let message = configuration::unpinned_providers(&hosts);
    for name in configuration::PROVIDER_HOSTS {
        assert!(message.contains(name), "{message}");
    }
    f.host.public.set(true);
    configuration::pin_providers(&f.host, &mut hosts);
    assert!(hosts.contains("1.1.1.1 api.x.ai"));
    assert_eq!(configuration::unpinned_providers(&hosts), "");
}

#[test]
fn verified_installations_need_an_authenticated_agent_and_a_parents_mute() {
    let f = fixture();
    fs::write(
        f.repository.paths().root.join("hub.env"),
        "FAMBUDDY_APP_ORIGINS=https://parent.example\n",
    )
    .unwrap();
    let agent = f.repository.paths().root.join("agent.json");
    assert!(verification::verify_installation(&f.repository, &f.host)
        .unwrap()
        .contains("muted"));
    f.host.muted.set(false);
    assert!(verification::verify_installation(&f.repository, &f.host).is_err());
    // An unmuted Buddy still authenticates, which is all the signed updater needs.
    verification::require_authenticated(&f.host, Path::new("device"), &agent).unwrap();
    f.host.unauthenticated.set(true);
    assert!(verification::require_authenticated(&f.host, Path::new("device"), &agent).is_err());
    f.host.muted.set(true);
    assert!(verification::verify_installation(&f.repository, &f.host).is_err());
}

#[path = "deployment/auto.rs"]
mod auto;
#[path = "deployment/avahi.rs"]
mod avahi;
#[path = "support/hardware.rs"]
mod hardware_support;
#[cfg(all(feature = "linux", target_os = "linux"))]
#[path = "deployment/updates.rs"]
mod updates;

#[cfg(all(feature = "linux", target_os = "linux"))]
#[path = "deployment/linux_host.rs"]
mod linux_host;
// A module of this harness rather than its own test binary: a binary that
// links the device crate but drives shell scripts contributes its own
// uncovered instantiations to the merged coverage report, which drags every
// file in the workspace below the per-file gate.
#[cfg(unix)]
#[path = "deployment/pi_installer.rs"]
mod pi_installer;
#[cfg(unix)]
#[test]
fn system_files_are_replaced_atomically_with_their_mode_and_never_through_directories() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    let owner = f.host.owner;
    let path = f
        .repository
        .paths()
        .system
        .join("etc/polkit-1/rules.d/rule");
    let file = |body: &str| PrivateFile {
        path: path.clone(),
        body: body.as_bytes().to_vec(),
        owner,
        mode: 0o644,
    };
    f.repository.inner.write_file(&file("first")).unwrap();
    f.repository.inner.write_file(&file("second")).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "second");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(f.repository.inner.write_file(&file("third")).is_err());
    assert!(f.repository.inner.remove_file(&path).is_err());
    fs::remove_dir(&path).unwrap();
    f.repository.inner.remove_file(&path).unwrap();
    let blocked = f.repository.paths().root.join("hub.env/below");
    assert!(f.repository.inner.remove_file(&blocked).is_err());
    assert!(f
        .repository
        .inner
        .write_file(&PrivateFile {
            path: "/".into(),
            ..file("root")
        })
        .is_err());
}
#[cfg(unix)]
#[test]
fn a_system_file_that_cannot_be_owned_leaves_no_temporary_file() {
    let f = fixture();
    if f.host.owner.uid == 0 {
        return; // root may give files away; ownership cannot fail here.
    }
    let path = f.repository.paths().system.join("owned");
    let result = f.repository.inner.write_file(&PrivateFile {
        path: path.clone(),
        body: b"body".to_vec(),
        owner: Account { uid: 0, gid: 0 },
        mode: 0o644,
    });
    assert!(result.is_err());
    assert!(!path.exists());
    assert_eq!(
        fs::read_dir(&f.repository.paths().system).unwrap().count(),
        0
    );
}

#[test]
fn the_on_device_ai_service_is_hardened_and_reachable_only_by_the_hub() {
    use fambuddy_device::domain::local_ai::*;
    let unit = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(UNIT_SOURCE),
    )
    .unwrap();
    for line in [
        // The unauthenticated server never runs without the rule that admits only the hub.
        "Requires=fambuddy-firewall.service",
        "DynamicUser=yes",
        "User=fambuddy-ai",
        "StandardOutput=null",
        "StandardError=null",
        "IPAddressDeny=any",
        "IPAddressAllow=localhost",
        "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6",
        "ReadOnlyPaths=/var/lib/fambuddy-ai/models",
        "ProtectSystem=strict",
        "ProtectHome=yes",
        "PrivateDevices=yes",
        "NoNewPrivileges=yes",
        "CapabilityBoundingSet=",
        "MemoryDenyWriteExecute=yes",
        "SystemCallFilter=@system-service",
        "MemoryMax=1536M",
        "MemorySwapMax=0",
        "Nice=10",
        "CPUWeight=20",
        "LimitCORE=0",
    ] {
        assert!(unit.lines().any(|l| l == line), "{line}");
    }
    // The unit's own command is the baseline build with the drop-in's arguments.
    assert!(unit
        .lines()
        .any(|l| l == format!("ExecStart={}", server_command(false))));
    assert!(server_command(true).starts_with("/opt/fambuddy/libexec/llama-server-dotprod "));
    assert!(server_command(false).contains(" --host 127.0.0.1 --port 8095 "));
    assert_eq!(hub_dropin(false), "[Service]\n");
    // Only the hub may reach the server's port.
    let rules = firewall::rules(
        &accounts(),
        &["10.0.0.0/24".into()],
        &["1.1.1.1".parse().unwrap()],
        &[],
    )
    .unwrap();
    let hub = rules
        .find("meta skuid 101 oifname \"lo\" ip daddr 127.0.0.1 tcp dport 8095 accept")
        .unwrap();
    let others = rules.find("oifname \"lo\" tcp dport 8095 drop").unwrap();
    assert!(hub < others);
    // The CPU decides the build.
    assert!(dot_product("Features\t: fp asimd asimddp cpuid\n"));
    assert!(!dot_product("Features\t: fp asimd cpuid\nflags: asimddp\n"));
}

#[test]
fn an_upgrade_without_hardware_settings_refreshes_and_restarts_an_installed_ai_service() {
    use fambuddy_device::domain::local_ai::{UNIT, UNIT_SOURCE};
    let restarted = |f: &Fixture| {
        f.host
            .commands
            .borrow()
            .iter()
            .any(|c| c.program == "systemctl" && c.args == ["try-restart", UNIT])
    };
    // Not installed: left alone.
    let f = fixture();
    fs::write(f.options.repo.join(UNIT_SOURCE), "ai unit").unwrap();
    upgrade::upgrade(&f.repository, &f.host, &f.options).unwrap();
    assert!(!f.repository.paths().units.join(UNIT).exists());
    assert!(!restarted(&f));
    // Installed: the release's unit, and a restart on the new server build.
    let f = fixture();
    fs::write(f.options.repo.join(UNIT_SOURCE), "ai unit").unwrap();
    fs::write(f.repository.paths().units.join(UNIT), "old ai unit").unwrap();
    upgrade::upgrade(&f.repository, &f.host, &f.options).unwrap();
    assert_eq!(
        fs::read_to_string(f.repository.paths().units.join(UNIT)).unwrap(),
        "ai unit"
    );
    assert!(restarted(&f));
}
