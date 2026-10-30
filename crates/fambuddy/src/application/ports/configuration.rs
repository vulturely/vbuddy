use std::path::Path;

pub trait ConfigurationRepository {
    fn read(&self, path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>>;
    fn private_key(&self, path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>>;
}
