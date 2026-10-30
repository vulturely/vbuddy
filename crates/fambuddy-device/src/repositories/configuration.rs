//! File-backed installed configuration; services never read persistent files directly.
use crate::{application::ports::deployment::ConfigurationRepository, Result};
use std::path::Path;
pub struct FileConfigurationRepository;
impl ConfigurationRepository for FileConfigurationRepository {
    fn text(&self, path: &Path) -> Result<String> {
        Ok(std::fs::read_to_string(path)?)
    }
    fn exists(&self, path: &Path) -> bool {
        path.is_file()
    }
}

impl FileConfigurationRepository {
    pub fn status_record(&self, path: &Path) -> Result<Option<(String, std::time::SystemTime)>> {
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => Ok(Some((
                std::fs::read_to_string(path)?.trim().to_owned(),
                metadata.modified()?,
            ))),
            Ok(_) => Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}
