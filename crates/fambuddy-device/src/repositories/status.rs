use crate::{
    application::ports::status::StatusRepository,
    domain::update::{UpdateRequest, UpdateStatus, MAX_EXCHANGE},
};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    path::Path,
};
pub struct FileStatusRepository;
/// Writes a small file by renaming a fresh one over it, so readers never see a partial
/// file.
fn replace(path: &Path, body: &[u8]) -> crate::Result<()> {
    let parent = path.parent().ok_or("Status path has no parent")?;
    let staged = parent.join(format!(".status-{}", uuid::Uuid::new_v4()));
    let result = (|| -> crate::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o640);
        }
        let mut file = options.open(&staged)?;
        file.write_all(body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o640))?;
        }
        file.sync_all()?;
        std::fs::rename(&staged, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(staged);
    }
    result
}
impl StatusRepository for FileStatusRepository {
    fn indicator(&self, path: &Path, state: &str) -> crate::Result<()> {
        if !matches!(
            state,
            "offline-muted"
                | "muted"
                | "local-listening"
                | "live-talk"
                | "live-view"
                | "reading"
                | "speaking"
        ) {
            return Err("Invalid indicator state".into());
        }
        replace(path, format!("{state}\n").as_bytes())
    }
    fn update_status(&self, path: &Path) -> crate::Result<Option<UpdateStatus>> {
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut body = vec![];
        file.take(MAX_EXCHANGE + 1).read_to_end(&mut body)?;
        UpdateStatus::parse(&body).map(Some)
    }
    fn update_request(&self, path: &Path, request: &UpdateRequest) -> crate::Result<()> {
        replace(path, &serde_json::to_vec(request)?)
    }
}
