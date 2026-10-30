//! The screen's saved preferences: a small private JSON file beside the agent credential.
use crate::{
    application::ports::display::ScreenPreferencesRepository, domain::display::ScreenPreferences,
};
use std::{fs::OpenOptions, io::Write, path::PathBuf};

const MAX_BYTES: u64 = 1024;

pub struct FileScreenPreferences {
    path: PathBuf,
}
impl FileScreenPreferences {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}
impl ScreenPreferencesRepository for FileScreenPreferences {
    fn load(&self) -> crate::Result<Option<ScreenPreferences>> {
        let metadata = match std::fs::symlink_metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if !metadata.is_file() || metadata.len() > MAX_BYTES {
            return Err("Invalid screen preferences".into());
        }
        let value: ScreenPreferences = serde_json::from_slice(&std::fs::read(&self.path)?)?;
        if value.volume.is_some_and(|level| level > 100) {
            return Err("Invalid screen preferences".into());
        }
        Ok(Some(value))
    }
    fn save(&self, preferences: &ScreenPreferences) -> crate::Result<()> {
        let parent = self
            .path
            .parent()
            .ok_or("Screen preferences path has no parent")?;
        let staged = parent.join(format!(".screen-{}", uuid::Uuid::new_v4()));
        let result = (|| -> crate::Result<()> {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&staged)?;
            file.write_all(&serde_json::to_vec(preferences)?)?;
            file.sync_all()?;
            std::fs::rename(&staged, &self.path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(staged);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::FileScreenPreferences;
    use crate::{
        application::ports::display::ScreenPreferencesRepository,
        domain::display::ScreenPreferences,
    };

    #[test]
    fn saves_and_loads_private_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileScreenPreferences::new(dir.path().join("screen.json"));
        assert_eq!(store.load().unwrap(), None);
        let preferences = ScreenPreferences {
            volume: Some(35),
            muted: true,
            theme: crate::domain::display::Theme::Dark,
        };
        store.save(&preferences).unwrap();
        assert_eq!(store.load().unwrap(), Some(preferences));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("screen.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(
            dir.path().join("screen.json"),
            r#"{"volume":5,"muted":false}"#,
        )
        .unwrap();
        assert_eq!(
            store.load().unwrap().unwrap().theme,
            crate::domain::display::Theme::Light
        );
        std::fs::write(
            dir.path().join("screen.json"),
            r#"{"volume":101,"muted":false}"#,
        )
        .unwrap();
        assert!(store.load().is_err());
        std::fs::write(
            dir.path().join("screen.json"),
            r#"{"volume":1,"muted":false,"x":1}"#,
        )
        .unwrap();
        assert!(store.load().is_err());
        std::fs::write(dir.path().join("screen.json"), vec![b' '; 2048]).unwrap();
        assert!(store.load().is_err());
        let missing = FileScreenPreferences::new(dir.path().join("none").join("screen.json"));
        assert!(missing.save(&preferences).is_err());
    }
}
