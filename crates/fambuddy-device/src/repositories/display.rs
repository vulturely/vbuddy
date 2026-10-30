//! Installed immutable build files and private temporary browser profiles.
use crate::{
    application::ports::display::{Asset, AssetRepository},
    Result,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct FileAssets {
    root: PathBuf,
}
impl FileAssets {
    pub fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            root: root.canonicalize()?,
        })
    }
}
impl AssetRepository for FileAssets {
    fn read(&self, path: &str) -> Result<Option<Asset>> {
        let candidate = match self.root.join(path).canonicalize() {
            Ok(path) => path,
            Err(_) => return Ok(None),
        };
        if !candidate.starts_with(&self.root)
            || !candidate.is_file()
            || fs::metadata(&candidate)?.len() > 2 * 1024 * 1024
        {
            return Ok(None);
        }
        let body = {
            use std::io::Read;
            let mut bytes = Vec::new();
            fs::File::open(&candidate)?
                .take(2 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)?;
            bytes
        };
        if body.len() > 2 * 1024 * 1024 {
            return Ok(None);
        }
        let content_type = match candidate.extension().and_then(|s| s.to_str()).unwrap_or("") {
            "html" => "text/html; charset=utf-8",
            "js" => "text/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "ico" => "image/x-icon",
            "woff2" => "font/woff2",
            _ => "application/octet-stream",
        };
        Ok(Some(Asset { body, content_type }))
    }
}

#[cfg(all(feature = "linux", target_os = "linux"))]
pub struct BrowserProfile {
    path: PathBuf,
}
#[cfg(all(feature = "linux", target_os = "linux"))]
impl BrowserProfile {
    pub fn create() -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let path = std::env::temp_dir().join(format!("fambuddy-display-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self { path })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}
#[cfg(all(feature = "linux", target_os = "linux"))]
impl Drop for BrowserProfile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
