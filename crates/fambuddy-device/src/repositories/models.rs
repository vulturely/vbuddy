//! Model artifact checksums, same-filesystem staging, and bounded safe extraction.
use crate::{application::ports::deployment::ModelRepository, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
pub struct FileModelRepository;
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
    Ok(())
}
fn public_model(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let metadata = fs::symlink_metadata(path)?;
        if metadata.file_type().is_symlink() {
            return Err("Published model must not be a symbolic link".into());
        }
        set_mode(path, if metadata.is_dir() { 0o755 } else { 0o644 })?;
        if metadata.is_dir() {
            for entry in fs::read_dir(path)? {
                public_model(&entry?.path())?;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
impl ModelRepository for FileModelRepository {
    fn prepare(&self, directory: &Path) -> Result<()> {
        fs::create_dir_all(directory)?;
        set_mode(directory, 0o755)?;
        Ok(())
    }
    fn digest(&self, path: &Path) -> Result<String> {
        let mut input = File::open(path)?;
        let mut digest = Sha256::new();
        let mut chunk = [0; 65536];
        loop {
            let count = input.read(&mut chunk)?;
            if count == 0 {
                break;
            }
            digest.update(&chunk[..count]);
        }
        Ok(format!("{:x}", digest.finalize()))
    }
    fn model_json(&self, path: &Path) -> Result<serde_json::Value> {
        Ok(serde_json::from_reader(File::open(path)?)?)
    }
    fn exists(&self, path: &Path) -> bool {
        path.is_file()
    }
    fn create_stage(&self, directory: &Path) -> Result<PathBuf> {
        let path = directory.join(format!(".model-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&path)?;
        public_model(&path)?;
        Ok(path)
    }
    fn promote(&self, source: &Path, destination: &Path) -> Result<()> {
        public_model(source)?;
        fs::rename(source, destination)?;
        Ok(())
    }
    fn remove_stage(&self, path: &Path) -> Result<()> {
        fs::remove_dir_all(path)?;
        Ok(())
    }
    fn extract(&self, archive: &Path, directory: &Path, name: &str) -> Result<()> {
        extract_archive(archive, directory, name)
    }
}
#[cfg(all(target_os = "linux", feature = "linux"))]
fn extract_archive(path: &Path, directory: &Path, name: &str) -> Result<()> {
    if directory.join(name).exists() {
        return Err("Model directory already exists".into());
    }
    let stage = FileModelRepository.create_stage(directory)?;
    let result: Result<()> = (|| {
        let mut archive = zip::ZipArchive::new(File::open(path)?)?;
        let mut total = 0u64;
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index)?;
            let enclosed = entry.enclosed_name().ok_or("Unsafe model archive path")?;
            if enclosed
                .components()
                .next()
                .and_then(|c| c.as_os_str().to_str())
                != Some(name)
                || entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000)
            {
                return Err("Unsafe model archive member".into());
            }
            total = total
                .checked_add(entry.size())
                .ok_or("Model archive too large")?;
            if total > 2 * 1024 * 1024 * 1024 {
                return Err("Model archive too large".into());
            }
            let target = stage.join(enclosed);
            if entry.is_dir() {
                fs::create_dir_all(target)?
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?
                }
                let mut out = File::create(target)?;
                let written = std::io::copy(&mut entry, &mut out)?;
                if written > 2 * 1024 * 1024 * 1024 {
                    return Err("Model archive member too large".into());
                }
                out.sync_all()?;
            }
        }
        public_model(&stage.join(name))?;
        fs::rename(stage.join(name), directory.join(name))?;
        Ok(())
    })();
    let cleanup = fs::remove_dir_all(&stage);
    result?;
    cleanup?;
    Ok(())
}
#[cfg(not(all(target_os = "linux", feature = "linux")))]
fn extract_archive(_path: &Path, _directory: &Path, _name: &str) -> Result<()> {
    Err("Model extraction requires the native Linux adapter".into())
}
