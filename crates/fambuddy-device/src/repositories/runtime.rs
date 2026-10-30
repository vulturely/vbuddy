//! Bounded reads of existing installed device configuration and credentials.
use crate::{application::ports::startup::RuntimeRepository, Result};
use std::{fs::File, io::Read, path::Path};

pub struct RuntimeFiles;
impl RuntimeRepository for RuntimeFiles {
    fn read(&self, path: &Path, limit: u64) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err("Installed file exceeds limit".into());
        }
        Ok(bytes)
    }
}
