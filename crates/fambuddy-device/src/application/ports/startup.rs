use crate::Result;
use std::path::Path;
pub trait RuntimeRepository {
    fn read(&self, path: &Path, limit: u64) -> Result<Vec<u8>>;
}
