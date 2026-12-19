//! Native command orchestration and platform effects, explicit and injectable.
use crate::{
    domain::{
        commands::{Command, GatewayMaterial, Output, ViewerOptions},
        configuration::Configuration,
        deployment::{ProvisionOptions, UpgradeOptions, UpgradeOutcome},
        display::DisplayOptions,
    },
    Result,
};
use std::{
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
};
pub trait CommandServices {
    fn execute(&self, command: Command, output: &mut dyn std::io::Write) -> Result<Output>;
}
pub trait NativeCommandHost {
    fn agent(
        &self,
        config: Configuration,
        material: GatewayMaterial,
        display: DisplayOptions,
    ) -> Result<()>;
    fn capture(&self, config: &Configuration) -> Result<()>;
    fn enroll(&self, config: &Configuration) -> Result<Vec<Vec<f64>>>;
    fn listen_test(&self, config: &Configuration, seconds: u64) -> Result<serde_json::Value>;
    fn display(&self, options: ViewerOptions) -> Result<()>;
    fn synthesize(
        &self,
        model: &Path,
        text: &str,
        data: &Path,
        output: &mut dyn std::io::Write,
    ) -> Result<()>;
    fn probe(&self, address: SocketAddr) -> Result<()>;
    fn gateway_status(
        &self,
        config: &Configuration,
        material: GatewayMaterial,
    ) -> Result<serde_json::Value>;
    fn provision(&self, repo: Option<&Path>, inputs: &ProvisionOptions) -> Result<String>;
    fn upgrade(&self, inputs: &UpgradeOptions) -> Result<UpgradeOutcome>;
    /// Install or upgrade from the hardware; progress lines go to `progress`. Returns
    /// the summary.
    fn auto_install(
        &self,
        options: &crate::domain::hardware::AutoOptions,
        progress: &mut dyn std::io::Write,
    ) -> Result<String>;
    fn screen(&self, enable: bool) -> Result<String>;
    /// Returns the updater status it recorded for the agent.
    fn update(&self, check_only: bool) -> Result<serde_json::Value>;
    fn verify(&self) -> Result<String>;
    fn voice_model(&self, directory: &Path, download: bool) -> Result<PathBuf>;
    fn install_models(&self, directory: &Path) -> Result<Vec<String>>;
    fn indicator(&self, status: &Path, led: &Path) -> Result<()>;
    fn firewall(&self, networks: &[String], providers: &[IpAddr], output: &Path) -> Result<()>;
    fn benchmark_voice(&self, directory: &Path, data: &Path) -> Result<serde_json::Value>;
    fn benchmark_recognition(
        &self,
        model: &Path,
        speaker: &Path,
        voice: &Path,
        data: &Path,
    ) -> Result<serde_json::Value>;
}
