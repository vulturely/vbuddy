//! The root updater's files. The request and indicator live in the agent's runtime
//! directory, which the agent owns, so they are opened without following links, must be
//! regular files and are read with a size bound. Everything the updater writes goes to
//! root-owned directories by atomic rename.
use crate::{
    application::ports::update::UpdateRepository,
    domain::update::{UpdatePaths, UpdateRequest, UpdateStatus, MAX_EXCHANGE},
    Result,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// An indicator state older than this means the agent is not running.
const INDICATOR_FRESHNESS: Duration = Duration::from_secs(10);

pub struct FileUpdateRepository {
    pub paths: UpdatePaths,
}

/// Opens a regular file without following a final symbolic link.
fn open(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err("Not a regular file".into());
    }
    Ok(file)
}
fn bounded(file: File, limit: u64) -> Result<Vec<u8>> {
    let mut body = vec![];
    file.take(limit + 1).read_to_end(&mut body)?;
    if body.len() as u64 > limit {
        return Err("File exceeds its size limit".into());
    }
    Ok(body)
}
/// Reads an optional file; only a missing file is `None`.
fn optional(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    match open(path) {
        Ok(file) => bounded(file, limit).map(Some),
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
/// Replaces `path` by renaming a new file over it, so a link planted there is replaced
/// rather than followed.
fn replace(path: &Path, body: &[u8], mode: u32) -> Result<()> {
    let parent = path.parent().ok_or("Missing parent directory")?;
    let temporary = parent.join(format!(".update-{}", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&temporary)?;
        file.write_all(body)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
fn directory(path: &Path, mode: u32) -> Result<()> {
    fs::create_dir_all(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Err("Updater directory is not a directory".into());
    }
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

impl FileUpdateRepository {
    fn downloads(&self) -> PathBuf {
        self.paths.state.join("download")
    }
    fn failed_file(&self) -> PathBuf {
        self.paths.state.join("failed-release")
    }
}

impl UpdateRepository for FileUpdateRepository {
    fn installed_version(&self) -> Result<Option<String>> {
        Ok(optional(&self.paths.installed, 64)?
            .map(|body| String::from_utf8_lossy(&body).trim().to_owned())
            .filter(|tag| !tag.is_empty()))
    }
    fn request(&self) -> Result<Option<UpdateRequest>> {
        optional(&self.paths.request, MAX_EXCHANGE)?
            .map(|body| UpdateRequest::parse(&body))
            .transpose()
    }
    fn indicator(&self) -> Option<String> {
        let file = open(&self.paths.indicator).ok()?;
        let updated = file.metadata().ok()?.modified().ok()?;
        if SystemTime::now()
            .duration_since(updated)
            .unwrap_or_default()
            >= INDICATOR_FRESHNESS
        {
            return None;
        }
        let body = bounded(file, 64).ok()?;
        Some(String::from_utf8_lossy(&body).trim().to_owned())
    }
    fn store_status(&self, status: &UpdateStatus) -> Result<()> {
        let parent = self
            .paths
            .status
            .parent()
            .ok_or("Missing status directory")?;
        directory(parent, 0o755)?;
        replace(&self.paths.status, &serde_json::to_vec(status)?, 0o644)
    }
    fn failed_version(&self) -> Result<Option<String>> {
        Ok(optional(&self.failed_file(), 64)?
            .map(|body| String::from_utf8_lossy(&body).trim().to_owned())
            .filter(|tag| !tag.is_empty()))
    }
    fn store_failed_version(&self, version: Option<&str>) -> Result<()> {
        directory(&self.paths.state, 0o700)?;
        match version {
            Some(tag) => replace(&self.failed_file(), tag.as_bytes(), 0o600),
            None => match fs::remove_file(self.failed_file()) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            },
        }
    }
    fn staging(&self) -> Result<PathBuf> {
        directory(&self.paths.state, 0o700)?;
        let downloads = self.downloads();
        if fs::symlink_metadata(&downloads).is_ok() {
            fs::remove_dir_all(&downloads)?;
        }
        fs::create_dir(&downloads)?;
        fs::set_permissions(&downloads, fs::Permissions::from_mode(0o700))?;
        fs::create_dir(downloads.join("bundle"))?;
        fs::set_permissions(downloads.join("bundle"), fs::Permissions::from_mode(0o755))?;
        Ok(downloads)
    }
    fn remove_staging(&self, path: &Path) -> Result<()> {
        if path != self.downloads() {
            return Err("Refusing to remove an unexpected directory".into());
        }
        match fs::remove_dir_all(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
    fn read(&self, path: &Path, limit: u64) -> Result<Vec<u8>> {
        bounded(open(path)?, limit)
    }
    fn digest(&self, path: &Path) -> Result<String> {
        crate::application::ports::deployment::ModelRepository::digest(
            &super::models::FileModelRepository,
            path,
        )
    }
    fn prepare_bundle(&self, bundle: &Path, application: &Path) -> Result<()> {
        // Releases carry their own native speech libraries; only an older release
        // without them reuses the installed ones.
        if bundle.join("target/native/lib/libpiper.so").is_file() {
            return Ok(());
        }
        for name in ["lib", "share"] {
            let installed = application.join(name);
            if installed.is_dir() {
                super::installation::copy_entry(
                    &installed,
                    &bundle.join("target/native").join(name),
                )?;
            }
        }
        Ok(())
    }
}
