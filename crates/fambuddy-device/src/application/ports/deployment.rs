//! Persistence and host interfaces consumed by administrator-only services.
use crate::{domain::deployment::*, Result};
use std::{
    net::IpAddr,
    path::{Path, PathBuf},
};

pub trait DeploymentHost {
    fn choose_network(&self, choices: &[String]) -> Result<usize>;

    fn run(&self, command: &CommandSpec) -> Result<CommandOutput>;
    fn resolve(&self, host: &str, port: u16, transport: Transport) -> Result<Vec<IpAddr>>;
    fn account(&self, name: &str) -> Result<Account>;
    fn effective_uid(&self) -> u32;
    fn random_key(&self) -> Result<[u8; 32]>;
    fn available(&self, program: &str) -> bool;
}
pub trait ConfigurationRepository {
    fn text(&self, path: &Path) -> Result<String>;
    fn json(&self, path: &Path) -> Result<serde_json::Value> {
        Ok(serde_json::from_str(&self.text(path)?)?)
    }
    fn exists(&self, path: &Path) -> bool;
}
pub trait DeploymentRepository: ConfigurationRepository + ModelRepository {
    fn paths(&self) -> &InstallationPaths;
    fn require_fresh(&self) -> Result<()>;
    fn require_existing(&self, hub: &Path, device: &Path) -> Result<()>;
    fn private_file(&self, file: &PrivateFile) -> Result<()>;
    fn replace_private(&self, path: &Path, body: &[u8]) -> Result<()>;
    /// Create or atomically replace a system file with exactly this owner and mode,
    /// creating its directory (mode 0755) when missing.
    fn write_file(&self, file: &PrivateFile) -> Result<()>;
    /// Remove a regular file; a missing file is not an error.
    fn remove_file(&self, path: &Path) -> Result<()>;
    fn finalize_tls(&self, hub: Account) -> Result<()>;
    fn create_backup(&self, release: &str) -> Result<PathBuf>;
    fn stage_application(&self, plan: &StageApplication) -> Result<()>;
    fn install_application(&self, staged: &Path) -> Result<()>;
    fn backup_configuration(&self, backup: &Path) -> Result<()>;
    fn save_units(&self, backup: &Path, paths: &[PathBuf]) -> Result<Vec<UnitBackup>>;
    fn swap_application(&self, backup: &Path, staged: &Path) -> Result<()>;
    fn apply_configuration(&self, files: &ConfigurationFiles) -> Result<()>;
    fn install_units(&self, repo: &Path, sources: &[(String, String)]) -> Result<()>;
    fn install_dropins(&self, files: &[(PathBuf, String)]) -> Result<()>;
    fn rollback(
        &self,
        backup: &Path,
        swapped: bool,
        files: &ConfigurationFiles,
        units: &[UnitBackup],
    ) -> Result<()>;
    fn display_bundle_available(&self, repo: &Path) -> bool;
}
pub trait ModelRepository {
    fn prepare(&self, directory: &Path) -> Result<()>;
    fn digest(&self, path: &Path) -> Result<String>;
    fn model_json(&self, path: &Path) -> Result<serde_json::Value>;
    fn exists(&self, path: &Path) -> bool;
    fn create_stage(&self, directory: &Path) -> Result<PathBuf>;
    fn promote(&self, source: &Path, destination: &Path) -> Result<()>;
    fn remove_stage(&self, path: &Path) -> Result<()>;
    fn extract(&self, archive: &Path, directory: &Path, name: &str) -> Result<()>;
}
