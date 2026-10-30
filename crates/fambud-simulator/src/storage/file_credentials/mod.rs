//! Filesystem implementation of the credential persistence port.
use crate::{
    application::ports::credentials::{CredentialRepository, Error},
    domain::credentials::DeviceCredential,
};
use std::{io::Write, path::Path};

pub struct FileCredentialRepository;

impl CredentialRepository for FileCredentialRepository {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn load(&self, path: &Path) -> Result<DeviceCredential, Error> {
        let contents = std::fs::read_to_string(path)?;
        let mut lines = contents.lines();
        Ok(DeviceCredential {
            device: lines.next().ok_or("Missing device ID")?.to_string(),
            token: lines.next().ok_or("Missing credential")?.to_string(),
        })
    }

    fn save_new(&self, path: &Path, credential: &DeviceCredential) -> Result<(), Error> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        file.write_all(format!("{}\n{}\n", credential.device, credential.token).as_bytes())?;
        file.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
