use super::configuration_port::ConfigurationRepository;
use std::path::Path;

pub struct ConfigurationService<R>(pub R);
impl<R: ConfigurationRepository> ConfigurationService<R> {
    pub fn database_key(&self, path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        self.0.private_key(path)
    }
    pub fn tls_identity(
        &self,
        certificate: &Path,
        key: &Path,
    ) -> Result<(Vec<u8>, Vec<u8>), Box<dyn std::error::Error>> {
        Ok((self.0.read(certificate)?, self.0.read(key)?))
    }
}
