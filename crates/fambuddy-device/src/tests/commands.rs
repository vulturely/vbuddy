use crate::{
    application::{
        ports::{
            commands::{CommandServices, NativeCommandHost},
            deployment::ModelRepository,
            startup::RuntimeRepository,
        },
        services::{commands::Services, startup::GatewayMaterial},
    },
    domain::{
        commands::{Command, Output, ViewerOptions},
        configuration::Configuration,
        deployment::{
            ProvisionOptions, UpgradeOptions, UpgradeOutcome, VOICE_ARTIFACTS, VOICE_MODEL,
        },
        display::DisplayOptions,
    },
    Result,
};
use std::{
    cell::{Cell, RefCell},
    io::{self, Write},
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    rc::Rc,
};
struct Files {
    root: Cell<bool>,
}
impl RuntimeRepository for Files {
    fn read(&self, path: &Path, _: u64) -> Result<Vec<u8>> {
        Ok(match path.to_str().unwrap() {
            "config" => serde_json::to_vec(&Configuration {
                capture_uid: if self.root.get() { 0 } else { 103 },
                credential_file: "token".into(),
                ca: "ca".into(),
                voice_model: Path::new("/models").join(VOICE_MODEL),
                ..Default::default()
            })?,
            "token" => b"vrd_paired".to_vec(),
            "ca" => b"certificate".to_vec(),
            _ => return Err("missing input".into()),
        })
    }
}
struct Models;
impl ModelRepository for Models {
    fn digest(&self, path: &Path) -> Result<String> {
        Ok(VOICE_ARTIFACTS
            .iter()
            .find(|(name, _)| path.ends_with(name))
            .unwrap()
            .1
            .into())
    }
    fn model_json(&self, _: &Path) -> Result<serde_json::Value> {
        Ok(serde_json::json!({"audio":{"sample_rate":22050}}))
    }
    fn prepare(&self, _: &Path) -> Result<()> {
        panic!("command startup cannot download")
    }
    fn exists(&self, _: &Path) -> bool {
        panic!("command startup validates hashes")
    }
    fn create_stage(&self, _: &Path) -> Result<PathBuf> {
        panic!("no stage")
    }
    fn promote(&self, _: &Path, _: &Path) -> Result<()> {
        panic!("no promote")
    }
    fn remove_stage(&self, _: &Path) -> Result<()> {
        panic!("no remove")
    }
    fn extract(&self, _: &Path, _: &Path, _: &str) -> Result<()> {
        panic!("no extract")
    }
}
struct Host {
    fail: Cell<bool>,
    events: Rc<RefCell<Vec<&'static str>>>,
}
impl Host {
    fn check(&self, name: &'static str) -> Result<()> {
        self.events.borrow_mut().push(name);
        if self.fail.get() {
            Err("native failure".into())
        } else {
            Ok(())
        }
    }
}
impl NativeCommandHost for Host {
    fn agent(
        &self,
        config: Configuration,
        material: GatewayMaterial,
        _: DisplayOptions,
    ) -> Result<()> {
        assert_eq!(config.capture_uid, 103);
        assert_eq!(material.credential, "vrd_paired");
        assert_eq!(material.certificate, b"certificate");
        self.check("agent")
    }
    fn capture(&self, _: &Configuration) -> Result<()> {
        self.check("capture")
    }
    fn enroll(&self, _: &Configuration) -> Result<Vec<Vec<f64>>> {
        self.check("enroll")?;
        Ok(vec![vec![0.25]])
    }
    fn listen_test(&self, _: &Configuration, _: u64) -> Result<serde_json::Value> {
        self.check("listen-test")?;
        Ok(serde_json::json!({"heard": []}))
    }
    fn display(&self, _: ViewerOptions) -> Result<()> {
        self.check("display")
    }
    fn synthesize(
        &self,
        model: &Path,
        text: &str,
        data: &Path,
        output: &mut dyn Write,
    ) -> Result<()> {
        assert_eq!(model, Path::new("voice"));
        assert_eq!(text, "authorized");
        assert_eq!(data, Path::new("data"));
        self.check("synthesize")?;
        output.write_all(b"first")?;
        output.flush()?;
        self.events.borrow_mut().push("after-first");
        output.write_all(b"second")?;
        Ok(())
    }
    fn probe(&self, _: SocketAddr) -> Result<()> {
        self.check("probe")
    }
    fn gateway_status(
        &self,
        _: &Configuration,
        material: GatewayMaterial,
    ) -> Result<serde_json::Value> {
        assert_eq!(material.credential, "vrd_paired");
        self.check("status")?;
        Ok(serde_json::json!({"muted":true}))
    }
    fn provision(&self, _: Option<&Path>, _: &ProvisionOptions) -> Result<String> {
        self.check("provision")?;
        Ok("Provisioned muted".into())
    }
    fn upgrade(&self, _: &UpgradeOptions) -> Result<UpgradeOutcome> {
        self.check("upgrade")?;
        Ok(UpgradeOutcome {
            message: "Upgraded.".into(),
            backup: "/backup".into(),
            devices: vec![],
        })
    }
    fn auto_install(
        &self,
        options: &crate::domain::hardware::AutoOptions,
        progress: &mut dyn Write,
    ) -> Result<String> {
        self.check("auto")?;
        writeln!(progress, "Checking the hardware...")?;
        Ok(format!("Installed from {}", options.repo.display()))
    }
    fn screen(&self, enable: bool) -> Result<String> {
        self.check("screen")?;
        Ok(format!("screen {enable}"))
    }
    fn update(&self, check_only: bool) -> Result<serde_json::Value> {
        self.check("update")?;
        Ok(serde_json::json!({"check_only":check_only}))
    }
    fn verify(&self) -> Result<String> {
        self.check("verify")?;
        Ok("Verified".into())
    }
    fn voice_model(&self, _: &Path, _: bool) -> Result<PathBuf> {
        self.check("voice")?;
        Ok("/pinned/voice.onnx".into())
    }
    fn install_models(&self, _: &Path) -> Result<Vec<String>> {
        self.check("models")?;
        Ok(vec!["recognition".into(), "speaker".into()])
    }
    fn indicator(&self, _: &Path, _: &Path) -> Result<()> {
        self.check("indicator")
    }
    fn firewall(&self, _: &[String], _: &[IpAddr], _: &Path) -> Result<()> {
        self.check("firewall")
    }
    fn benchmark_voice(&self, _: &Path, _: &Path) -> Result<serde_json::Value> {
        self.check("benchmark-voice")?;
        Ok(serde_json::json!({"samples":3}))
    }
    fn benchmark_recognition(
        &self,
        _: &Path,
        _: &Path,
        _: &Path,
        _: &Path,
    ) -> Result<serde_json::Value> {
        self.check("benchmark-recognition")?;
        Ok(serde_json::json!({"samples":3}))
    }
}
fn commands() -> Vec<Command> {
    vec![
        Command::Agent("config".into()),
        Command::Capture {
            config: "config".into(),
            enroll: false,
        },
        Command::Capture {
            config: "config".into(),
            enroll: true,
        },
        Command::ListenTest {
            config: "config".into(),
            seconds: 15,
        },
        Command::GatewayStatus("config".into()),
        Command::Display(ViewerOptions {
            socket: "socket".into(),
            assets: "assets".into(),
            port: 0,
            no_browser: true,
        }),
        Command::Synthesize {
            model: "voice".into(),
            data: "data".into(),
            input: b"authorized".to_vec(),
            volume: 100,
        },
        Command::Probe("127.0.0.1:44".parse().unwrap()),
        Command::Provision {
            repo: None,
            inputs: ProvisionOptions {
                interface: None,
                address: "192.168.1.2".into(),
                lan: "192.168.1.0/24".into(),
                hostname: "buddy.local".into(),
                app_origin: "https://app.example".into(),
                media: Default::default(),
                hardware: None,
                role: None,
            },
        },
        Command::Upgrade(UpgradeOptions {
            repo: "repo".into(),
            hub_binary: "hub".into(),
            device_binary: "device".into(),
            models: "models".into(),
            app_origin: "https://app.example".into(),
            networks: vec!["192.168.1.0/24".into()],
            media: Default::default(),
            hardware: None,
            role: None,
        }),
        Command::AutoInstall(crate::domain::hardware::AutoOptions {
            repo: "bundle".into(),
            provision: ProvisionOptions {
                interface: None,
                address: String::new(),
                lan: String::new(),
                hostname: String::new(),
                app_origin: String::new(),
                media: Default::default(),
                hardware: None,
                role: None,
            },
            networks: vec![],
            screen: crate::domain::hardware::ScreenChoice::Auto,
            redetect: false,
            listening: None,
        }),
        Command::Screen { enable: true },
        Command::Update { check_only: true },
        Command::Update { check_only: false },
        Command::VerifyInstalled,
        Command::VoiceModel {
            directory: "models".into(),
            download: false,
        },
        Command::InstallModels("models".into()),
        Command::Indicator {
            status: "status".into(),
            led: "led".into(),
        },
        Command::Firewall {
            networks: vec!["192.168.1.0/24".into()],
            providers: vec!["8.8.8.8".parse().unwrap()],
            output: "rules".into(),
        },
        Command::BenchmarkVoice {
            directory: "models".into(),
            data: "data".into(),
        },
        Command::BenchmarkRecognition {
            model: "model".into(),
            speaker: "speaker".into(),
            voice: "voice".into(),
            data: "data".into(),
        },
    ]
}
#[test]
fn typed_command_composition_delegates_success_and_propagates_every_native_failure() {
    let files = Files {
        root: Cell::new(false),
    };
    let host = Host {
        fail: Cell::new(false),
        events: Default::default(),
    };
    let service = Services {
        files: &files,
        models: &Models,
        host: &host,
    };
    for command in commands() {
        let mut output = Vec::new();
        let result = service.execute(command.clone(), &mut output).unwrap();
        match &command {
            Command::Synthesize { .. } => assert_eq!(output, b"firstsecond"),
            Command::VoiceModel { .. } => {
                assert!(matches!(result, Output::Text(ref text) if text == "/pinned/voice.onnx"))
            }
            Command::AutoInstall(_) => {
                assert_eq!(output, b"Checking the hardware...\n");
                assert!(matches!(result, Output::Text(ref text) if text == "Installed from bundle"))
            }
            Command::Screen { .. } => {
                assert!(matches!(result, Output::Text(ref text) if text == "screen true"))
            }
            Command::InstallModels(_) => {
                assert!(matches!(result, Output::Lines(ref lines) if lines.len() == 2))
            }
            Command::GatewayStatus(_)
            | Command::ListenTest { .. }
            | Command::Update { .. }
            | Command::BenchmarkVoice { .. }
            | Command::BenchmarkRecognition { .. } => assert!(matches!(result, Output::Json(_))),
            _ => {}
        }
        host.fail.set(true);
        assert!(service.execute(command, &mut io::sink()).is_err());
        host.fail.set(false);
    }
    files.root.set(true);
    let count = host.events.borrow().len();
    assert!(service
        .execute(Command::Agent("config".into()), &mut io::sink())
        .is_err());
    assert_eq!(
        host.events.borrow().len(),
        count,
        "invalid privileges must precede native effects"
    );
    for command in [
        Command::Agent("missing".into()),
        Command::Capture {
            config: "missing".into(),
            enroll: false,
        },
        Command::GatewayStatus("missing".into()),
        Command::Synthesize {
            model: "voice".into(),
            data: "data".into(),
            input: vec![],
            volume: 100,
        },
        Command::Synthesize {
            model: "voice".into(),
            data: "data".into(),
            input: vec![0xff],
            volume: 100,
        },
        Command::Synthesize {
            model: "voice".into(),
            data: "data".into(),
            input: vec![b'x'; 8001],
            volume: 100,
        },
    ] {
        assert!(service.execute(command, &mut io::sink()).is_err());
    }
    assert_eq!(host.events.borrow().len(), count);
}
#[test]
fn synthesis_streams_and_flushes_incremental_chunks_before_native_completion() {
    struct Trace {
        events: Rc<RefCell<Vec<&'static str>>>,
        bytes: Vec<u8>,
    }
    impl Write for Trace {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.events.borrow_mut().push("write");
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.events.borrow_mut().push("flush");
            Ok(())
        }
    }
    let events = Rc::default();
    let host = Host {
        fail: Cell::new(false),
        events: Rc::clone(&events),
    };
    let service = Services {
        files: &Files {
            root: Cell::new(false),
        },
        models: &Models,
        host: &host,
    };
    let mut output = Trace {
        events: Rc::clone(&events),
        bytes: vec![],
    };
    service
        .execute(
            Command::Synthesize {
                model: "voice".into(),
                data: "data".into(),
                input: b"authorized".to_vec(),
                volume: 100,
            },
            &mut output,
        )
        .unwrap();
    assert_eq!(
        *events.borrow(),
        ["synthesize", "write", "flush", "after-first", "write"]
    );
    assert_eq!(output.bytes, b"firstsecond");
}
