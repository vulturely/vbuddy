//! Linux command effects; policy and command parsing remain in services/presentation.
use super::{agent, gateway::Gateway, provision, viewer};
use crate::{
    application::{ports::commands::NativeCommandHost, services::startup::GatewayMaterial},
    domain::{
        commands::ViewerOptions,
        configuration::Configuration,
        deployment::{ProvisionOptions, UpgradeOptions, UpgradeOutcome},
        display::DisplayOptions,
    },
    Result,
};
use std::{
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    time::Duration,
};
pub struct NativeCommands {
    runtime: tokio::runtime::Runtime,
}
impl NativeCommands {
    pub fn new() -> Result<Self> {
        Ok(Self {
            runtime: tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?,
        })
    }
}
impl NativeCommandHost for NativeCommands {
    fn agent(
        &self,
        config: Configuration,
        material: GatewayMaterial,
        display: DisplayOptions,
    ) -> Result<()> {
        self.runtime.block_on(async {
            let gateway =
                Gateway::connect(&config, &material.credential, material.certificate).await?;
            let agent = crate::application::services::bridge::linux::Agent::new(config, gateway);
            if display.enabled {
                agent.watch_network();
            }
            agent.watch_updates();
            agent.watch_screen();
            agent.watch_timers();
            let _display = if display.enabled {
                Some(super::display_ipc::DisplayServer::bind(
                    &display,
                    agent.clone(),
                )?)
            } else {
                None
            };
            agent::run(agent).await
        })
    }
    fn capture(&self, config: &Configuration) -> Result<()> {
        crate::application::services::capture::linux::run(config)
    }
    fn enroll(&self, config: &Configuration) -> Result<Vec<Vec<f64>>> {
        crate::application::services::capture::linux::enroll(config)
    }
    fn listen_test(&self, config: &Configuration, seconds: u64) -> Result<serde_json::Value> {
        crate::application::services::capture::linux::listen_test(config, seconds)
    }
    fn display(&self, options: ViewerOptions) -> Result<()> {
        self.runtime.block_on(viewer::run(options))
    }
    fn synthesize(
        &self,
        model: &Path,
        text: &str,
        data: &Path,
        mut output: &mut dyn std::io::Write,
    ) -> Result<()> {
        super::speech::synthesize_with_data(model, text, data, &mut output)
    }
    fn probe(&self, address: SocketAddr) -> Result<()> {
        std::net::TcpStream::connect_timeout(&address, Duration::from_secs(1))?;
        Ok(())
    }
    fn gateway_status(
        &self,
        config: &Configuration,
        material: GatewayMaterial,
    ) -> Result<serde_json::Value> {
        self.runtime.block_on(async {
            let gateway =
                Gateway::connect(config, &material.credential, material.certificate).await?;
            let output = gateway
                .command(fambuddy::grpc::device_command_request::Command::Voices(
                    fambuddy::grpc::NoArguments {},
                ))
                .await?;
            Ok(serde_json::to_value(
                super::gateway::snapshot(output).settings,
            )?)
        })
    }
    fn provision(&self, repo: Option<&Path>, inputs: &ProvisionOptions) -> Result<String> {
        match repo {
            Some(repo) => provision::install_system(repo, inputs),
            None => provision::provision(inputs),
        }
    }
    fn upgrade(&self, inputs: &UpgradeOptions) -> Result<UpgradeOutcome> {
        provision::upgrade(inputs)
    }
    fn auto_install(
        &self,
        options: &crate::domain::hardware::AutoOptions,
        progress: &mut dyn std::io::Write,
    ) -> Result<String> {
        provision::auto_install(options, progress)
    }
    fn screen(&self, enable: bool) -> Result<String> {
        provision::screen(enable)
    }
    fn update(&self, check_only: bool) -> Result<serde_json::Value> {
        Ok(match provision::update(check_only)? {
            Some(status) => serde_json::to_value(status)?,
            None => {
                serde_json::json!({ "skipped": "Another FamBuddy install or update is running" })
            }
        })
    }
    fn verify(&self) -> Result<String> {
        provision::verify_installation()
    }
    fn voice_model(&self, directory: &Path, download: bool) -> Result<PathBuf> {
        provision::voice_model(directory, download)
    }
    fn install_models(&self, directory: &Path) -> Result<Vec<String>> {
        provision::install_models(directory)
    }
    fn indicator(&self, status: &Path, led: &Path) -> Result<()> {
        super::indicator::run(status, led)
    }
    fn firewall(&self, networks: &[String], providers: &[IpAddr], output: &Path) -> Result<()> {
        provision::install_firewall(networks, providers, output)
    }
    fn benchmark_voice(&self, directory: &Path, data: &Path) -> Result<serde_json::Value> {
        super::diagnostics::benchmark_voice(directory, data)
    }
    fn benchmark_recognition(
        &self,
        model: &Path,
        speaker: &Path,
        voice: &Path,
        data: &Path,
    ) -> Result<serde_json::Value> {
        super::diagnostics::benchmark_recognition(model, speaker, voice, data)
    }
}
