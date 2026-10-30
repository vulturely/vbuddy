use crate::domain::credentials::DeviceCredential;
use std::path::Path;
pub type Error = Box<dyn std::error::Error>;

pub trait CredentialRepository {
    fn exists(&self, path: &Path) -> bool;
    fn load(&self, path: &Path) -> Result<DeviceCredential, Error>;
    fn save_new(&self, path: &Path, credential: &DeviceCredential) -> Result<(), Error>;
}
