//! Validate startup and bounded speech before delegating native command effects.
use crate::{
    application::{
        ports::{
            commands::{CommandServices, NativeCommandHost},
            deployment::ModelRepository,
            startup::RuntimeRepository,
        },
        services::startup,
    },
    domain::{
        commands::{Command, Output},
        display::DisplayOptions,
    },
    Result,
};
pub struct Services<'a, F, M, H> {
    pub files: &'a F,
    pub models: &'a M,
    pub host: &'a H,
}
impl<F: RuntimeRepository, M: ModelRepository, H: NativeCommandHost> CommandServices
    for Services<'_, F, M, H>
{
    fn execute(&self, command: Command, output: &mut dyn std::io::Write) -> Result<Output> {
        match command {
            Command::Agent(path) => {
                let config = startup::agent_configuration(self.files, self.models, &path)?;
                let display = DisplayOptions::from_config(&serde_json::to_value(&config)?)?;
                let material = startup::gateway_material(self.files, &config)?;
                self.host.agent(config, material, display)?;
                Ok(Output::Silent)
            }
            Command::Capture { config, enroll } => {
                let config = startup::configuration(self.files, &config)?;
                if enroll {
                    Ok(Output::Json(serde_json::to_value(
                        self.host.enroll(&config)?,
                    )?))
                } else {
                    self.host.capture(&config)?;
                    Ok(Output::Silent)
                }
            }
            Command::ListenTest { config, seconds } => {
                let config = startup::configuration(self.files, &config)?;
                Ok(Output::Json(self.host.listen_test(&config, seconds)?))
            }
            Command::GatewayStatus(path) => {
                let config = startup::configuration(self.files, &path)?;
                let material = startup::gateway_material(self.files, &config)?;
                Ok(Output::Json(self.host.gateway_status(&config, material)?))
            }
            Command::Display(options) => {
                self.host.display(options)?;
                Ok(Output::Silent)
            }
            Command::Synthesize {
                model,
                data,
                input,
                volume,
            } => {
                if input.len() > 8000 {
                    return Err("Speech exceeds limit".into());
                }
                let text = std::str::from_utf8(&input)?;
                if text.trim().is_empty() {
                    return Err("Invalid authorized speech".into());
                }
                let mut scaled = crate::domain::volume::ScaledWriter::new(output, volume);
                self.host.synthesize(&model, text, &data, &mut scaled)?;
                Ok(Output::Silent)
            }
            Command::Probe(address) => {
                self.host.probe(address)?;
                Ok(Output::Silent)
            }
            Command::Provision { repo, inputs } => {
                Ok(Output::Text(self.host.provision(repo.as_deref(), &inputs)?))
            }
            Command::Upgrade(inputs) => Ok(Output::Upgrade(self.host.upgrade(&inputs)?)),
            Command::AutoInstall(options) => {
                Ok(Output::Text(self.host.auto_install(&options, output)?))
            }
            Command::Screen { enable } => Ok(Output::Text(self.host.screen(enable)?)),
            Command::Update { check_only } => Ok(Output::Json(self.host.update(check_only)?)),
            Command::VerifyInstalled => Ok(Output::Text(self.host.verify()?)),
            Command::VoiceModel {
                directory,
                download,
            } => Ok(Output::Text(
                self.host
                    .voice_model(&directory, download)?
                    .display()
                    .to_string(),
            )),
            Command::InstallModels(directory) => {
                Ok(Output::Lines(self.host.install_models(&directory)?))
            }
            Command::Indicator { status, led } => {
                self.host.indicator(&status, &led)?;
                Ok(Output::Silent)
            }
            Command::Firewall {
                networks,
                providers,
                output,
            } => {
                self.host.firewall(&networks, &providers, &output)?;
                Ok(Output::Silent)
            }
            Command::BenchmarkVoice { directory, data } => {
                Ok(Output::Json(self.host.benchmark_voice(&directory, &data)?))
            }
            Command::BenchmarkRecognition {
                model,
                speaker,
                voice,
                data,
            } => Ok(Output::Json(
                self.host
                    .benchmark_recognition(&model, &speaker, &voice, &data)?,
            )),
        }
    }
}
