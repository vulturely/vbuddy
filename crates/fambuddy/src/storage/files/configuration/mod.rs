//! Filesystem adapter for server configuration, including private database-key checks.
use crate::application::configuration::ConfigurationRepository;
use std::path::Path;

pub struct FileConfigurationRepository;
impl ConfigurationRepository for FileConfigurationRepository {
    fn read(&self, path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        Ok(std::fs::read(path)?)
    }
    fn private_key(&self, path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let metadata = std::fs::symlink_metadata(path)?;
            if !metadata.file_type().is_file() || metadata.permissions().mode() & 0o077 != 0 {
                return Err("Database key must be a private 0600 file".into());
            }
        }
        self.read(path)
    }
}
#[cfg(test)]
mod tests;
