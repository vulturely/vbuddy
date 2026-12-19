//! Thin native command parsing, service dispatch and output formatting.
use crate::{
    application::{ports::commands::CommandServices, services::commands::Services},
    domain::commands::{Command, Output, ViewerOptions},
    domain::hardware::{AutoOptions, ScreenChoice},
    Result,
};
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::PathBuf,
};
struct Options {
    values: HashMap<String, Vec<String>>,
}
impl Options {
    fn parse(args: &[String]) -> Result<Self> {
        let mut values = HashMap::<String, Vec<String>>::new();
        let mut i = 0;
        while i < args.len() {
            let key = &args[i];
            if !key.starts_with("--") {
                return Err("Expected a named option".into());
            }
            i += 1;
            let value = if matches!(
                key.as_str(),
                "--download"
                    | "--no-browser"
                    | "--check-only"
                    | "--auto"
                    | "--screen"
                    | "--no-screen"
                    | "--redetect"
                    | "--enable-listening"
                    | "--disable-listening"
                    | "--on"
                    | "--off"
            ) {
                String::new()
            } else {
                let value = args
                    .get(i)
                    .filter(|v| !v.starts_with("--"))
                    .ok_or("Option value required")?;
                i += 1;
                value.clone()
            };
            values.entry(key.clone()).or_default().push(value);
        }
        Ok(Self { values })
    }
    fn get(&self, key: &str) -> Result<&str> {
        let values = self
            .values
            .get(key)
            .ok_or_else(|| format!("Required option: {key}"))?;
        if values.len() != 1 {
            return Err("Duplicate option".into());
        }
        Ok(&values[0])
    }
    fn optional(&self, key: &str) -> Option<&str> {
        self.values
            .get(key)
            .and_then(|v| v.first())
            .map(String::as_str)
    }
    fn flag(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }
    fn path(&self, key: &str, default: &str) -> PathBuf {
        PathBuf::from(self.optional(key).unwrap_or(default))
    }
    fn only(&self, keys: &[&str]) -> Result<()> {
        if self.values.keys().any(|k| !keys.contains(&k.as_str())) {
            return Err("Unknown command option".into());
        }
        if self.values.iter().any(|(key, values)| {
            values.len() > 1 && !["--lan", "--turn-url", "--provider-ip"].contains(&key.as_str())
        }) {
            return Err("Duplicate option".into());
        }
        Ok(())
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    let host = crate::adapters::linux::commands::NativeCommands::new()?;
    let services = Services {
        files: &crate::repositories::runtime::RuntimeFiles,
        models: &crate::repositories::models::FileModelRepository,
        host: &host,
    };
    run_with(
        args,
        &services,
        &mut std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
    )
}
fn run_with(
    args: Vec<String>,
    services: &dyn CommandServices,
    input: &mut dyn Read,
    output: &mut dyn Write,
) -> Result<()> {
    let name = args.first().ok_or("Command required")?;
    let options = Options::parse(&args[1..])?;
    let data = || options.path("--espeak-data", "/opt/fambuddy/share/espeak-ng-data");
    let command = match name.as_str() {
        "agent" => {
            options.only(&["--config"])?;
            Command::Agent(options.get("--config")?.into())
        }
        "capture" | "enroll" => {
            options.only(&["--config"])?;
            Command::Capture {
                config: options.get("--config")?.into(),
                enroll: name == "enroll",
            }
        }
        "listen-test" => {
            options.only(&["--config", "--seconds"])?;
            Command::ListenTest {
                config: options.path("--config", "/etc/fambuddy/capture.json"),
                seconds: options.optional("--seconds").unwrap_or("15").parse()?,
            }
        }
        "display" => {
            options.only(&["--socket", "--assets", "--port", "--no-browser"])?;
            Command::Display(ViewerOptions {
                socket: options.path("--socket", "/run/fambuddy/display.sock"),
                assets: options.path("--assets", "/opt/fambuddy/display"),
                port: options.optional("--port").unwrap_or("0").parse()?,
                no_browser: options.flag("--no-browser"),
            })
        }
        "synthesize" => {
            options.only(&["--model", "--espeak-data", "--volume"])?;
            let model = options.get("--model")?.into();
            let volume: u8 = options.optional("--volume").unwrap_or("100").parse()?;
            if volume > crate::domain::volume::FULL {
                return Err("Volume must be 0 to 100".into());
            }
            let mut bytes = Vec::new();
            input.take(8001).read_to_end(&mut bytes)?;
            Command::Synthesize {
                model,
                data: data(),
                input: bytes,
                volume,
            }
        }
        "tcp-probe" => {
            options.only(&["--address", "--port"])?;
            Command::Probe(std::net::SocketAddr::new(
                options.get("--address")?.parse()?,
                options.get("--port")?.parse()?,
            ))
        }
        "gateway-status" => {
            options.only(&["--config"])?;
            Command::GatewayStatus(options.get("--config")?.into())
        }
        "install-system" if options.flag("--auto") => {
            options.only(&[
                "--auto",
                "--role",
                "--screen",
                "--no-screen",
                "--redetect",
                "--enable-listening",
                "--disable-listening",
                "--interface",
                "--address",
                "--repo",
                "--lan",
                "--hostname",
                "--app-origin",
                "--relay-origin",
                "--turn-url",
                "--camera-device",
            ])?;
            let screen = match (options.flag("--screen"), options.flag("--no-screen")) {
                (true, true) => return Err("Choose --screen or --no-screen, not both".into()),
                (true, false) => ScreenChoice::On,
                (false, true) => ScreenChoice::Off,
                (false, false) => ScreenChoice::Auto,
            };
            let listening = match (
                options.flag("--enable-listening"),
                options.flag("--disable-listening"),
            ) {
                (true, true) => {
                    return Err("Choose --enable-listening or --disable-listening, not both".into())
                }
                (true, false) => Some(true),
                (false, true) => Some(false),
                (false, false) => None,
            };
            Command::AutoInstall(AutoOptions {
                repo: options.path("--repo", "."),
                provision: crate::domain::deployment::ProvisionOptions {
                    interface: options.optional("--interface").map(str::to_owned),
                    address: options.optional("--address").unwrap_or_default().into(),
                    lan: options.optional("--lan").unwrap_or_default().into(),
                    hostname: options.optional("--hostname").unwrap_or_default().into(),
                    app_origin: options.optional("--app-origin").unwrap_or_default().into(),
                    media: media_options(&options),
                    hardware: None,
                    role: role(&options)?,
                },
                networks: options.values.get("--lan").cloned().unwrap_or_default(),
                screen,
                redetect: options.flag("--redetect"),
                listening,
            })
        }
        "screen" => {
            options.only(&["--on", "--off"])?;
            match (options.flag("--on"), options.flag("--off")) {
                (true, false) => Command::Screen { enable: true },
                (false, true) => Command::Screen { enable: false },
                _ => return Err("Choose screen --on or screen --off".into()),
            }
        }
        "provision" | "install-system" => {
            let mut allowed = vec![
                "--interface",
                "--address",
                "--repo",
                "--lan",
                "--hostname",
                "--app-origin",
                "--relay-origin",
                "--turn-url",
                "--camera-device",
            ];
            // Only a full installation chooses the role.
            if name == "install-system" {
                allowed.push("--role");
            }
            options.only(&allowed)?;
            Command::Provision {
                repo: (name == "install-system").then(|| options.path("--repo", ".")),
                inputs: crate::domain::deployment::ProvisionOptions {
                    interface: options.optional("--interface").map(str::to_owned),
                    address: options.optional("--address").unwrap_or_default().into(),
                    lan: options.optional("--lan").unwrap_or_default().into(),
                    hostname: options.optional("--hostname").unwrap_or_default().into(),
                    app_origin: options.get("--app-origin")?.into(),
                    media: media_options(&options),
                    hardware: None,
                    role: role(&options)?,
                },
            }
        }
        "upgrade" => {
            options.only(&[
                "--repo",
                "--binary",
                "--device-binary",
                "--models",
                "--app-origin",
                "--lan",
                "--relay-origin",
                "--turn-url",
                "--camera-device",
                "--role",
            ])?;
            Command::Upgrade(crate::domain::deployment::UpgradeOptions {
                repo: options.path("--repo", "."),
                hub_binary: options.path("--binary", "target/release/fambuddy-hub"),
                device_binary: options.path("--device-binary", "target/release/fambuddy-device"),
                models: options.path("--models", "models/voice"),
                app_origin: options.optional("--app-origin").unwrap_or_default().into(),
                networks: options.values.get("--lan").cloned().unwrap_or_default(),
                media: media_options(&options),
                hardware: None,
                role: role(&options)?,
            })
        }
        "update" => {
            options.only(&["--check-only"])?;
            Command::Update {
                check_only: options.flag("--check-only"),
            }
        }
        "verify-installed" => {
            options.only(&[])?;
            Command::VerifyInstalled
        }
        "voice-model" => {
            options.only(&["--directory", "--download"])?;
            Command::VoiceModel {
                directory: options.path("--directory", "/opt/fambuddy/models"),
                download: options.flag("--download"),
            }
        }
        "install-models" => {
            options.only(&["--directory"])?;
            Command::InstallModels(options.path("--directory", "/opt/fambuddy/models"))
        }
        "indicator" => {
            options.only(&["--status", "--led"])?;
            Command::Indicator {
                status: options.path("--status", "/run/fambuddy/state"),
                led: options.path("--led", "/sys/class/leds/ACT"),
            }
        }
        "firewall" => {
            options.only(&["--lan", "--provider-ip", "--output"])?;
            Command::Firewall {
                networks: options
                    .values
                    .get("--lan")
                    .cloned()
                    .ok_or("Explicit --lan required")?,
                providers: options
                    .values
                    .get("--provider-ip")
                    .ok_or("Pinned --provider-ip required")?
                    .iter()
                    .map(|value| value.parse())
                    .collect::<std::result::Result<_, _>>()?,
                output: options.get("--output")?.into(),
            }
        }
        "benchmark-voice" => {
            options.only(&["--models", "--espeak-data"])?;
            Command::BenchmarkVoice {
                directory: options.path("--models", "/opt/fambuddy/models"),
                data: data(),
            }
        }
        "benchmark" | "benchmark-recognition" => {
            options.only(&[
                "--model",
                "--speaker-model",
                "--voice-model",
                "--espeak-data",
            ])?;
            Command::BenchmarkRecognition {
                model: options.path(
                    "--model",
                    "/opt/fambuddy/models/vosk-model-small-en-us-0.15",
                ),
                speaker: options.path("--speaker-model", "/opt/fambuddy/models/vosk-model-spk-0.4"),
                voice: options.path(
                    "--voice-model",
                    "/opt/fambuddy/models/en_US-ljspeech-medium.onnx",
                ),
                data: data(),
            }
        }
        _ => return Err("Unknown native device command".into()),
    };
    match services.execute(command, output)? {
        Output::Silent => {}
        Output::Text(text) => writeln!(output, "{text}")?,
        Output::Json(value) => serde_json::to_writer(&mut *output, &value)?,
        Output::Upgrade(result) => writeln!(
            output,
            "{} Backup: {}",
            result.message,
            result.backup.display()
        )?,
        Output::Lines(lines) => {
            for line in lines {
                writeln!(output, "{line}")?;
            }
        }
    }
    output.flush()?;
    Ok(())
}
/// `--role buddy` or `--role sibling`, when given; any other value is refused.
fn role(options: &Options) -> Result<Option<crate::domain::deployment::Role>> {
    options
        .optional("--role")
        .map(crate::domain::deployment::Role::parse)
        .transpose()
}
fn media_options(options: &Options) -> crate::domain::deployment::MediaOptions {
    crate::domain::deployment::MediaOptions {
        relay_origin: options.optional("--relay-origin").map(str::to_owned),
        turn_urls: options.values.get("--turn-url").cloned(),
        camera_device: options.optional("--camera-device").map(str::to_owned),
    }
}
#[cfg(test)]
#[path = "../tests/cli.rs"]
mod tests;
