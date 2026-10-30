//! Private/atomic installation files, staging, backups and rollback mechanics.
use super::configuration::FileConfigurationRepository;
use crate::{
    application::ports::deployment::{
        ConfigurationRepository, DeploymentRepository, ModelRepository,
    },
    domain::deployment::*,
    Result,
};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

pub struct InstallationRepository {
    pub paths: InstallationPaths,
}
impl InstallationRepository {
    pub fn new(paths: InstallationPaths) -> Self {
        Self { paths }
    }
    pub fn upgrade_lock(&self) -> Result<UpgradeLock> {
        UpgradeLock::acquire(&self.paths.lock)
    }
}
impl ConfigurationRepository for InstallationRepository {
    fn text(&self, path: &Path) -> Result<String> {
        FileConfigurationRepository.text(path)
    }
    fn exists(&self, path: &Path) -> bool {
        path.is_file()
    }
}
#[cfg(unix)]
fn mode(path: &Path, permissions: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(permissions))?;
    Ok(())
}
#[cfg(not(unix))]
fn mode(_path: &Path, _permissions: u32) -> Result<()> {
    Err("Private installations require a Unix filesystem".into())
}
#[cfg(unix)]
fn owner(path: &Path, account: Account) -> Result<()> {
    std::os::unix::fs::chown(path, Some(account.uid), Some(account.gid))?;
    Ok(())
}
#[cfg(not(unix))]
fn owner(_path: &Path, _account: Account) -> Result<()> {
    Err("Private installation ownership requires Unix".into())
}
#[cfg(unix)]
fn metadata_owner(metadata: &fs::Metadata) -> Account {
    use std::os::unix::fs::MetadataExt;
    Account {
        uid: metadata.uid(),
        gid: metadata.gid(),
    }
}
#[cfg(not(unix))]
fn metadata_owner(_metadata: &fs::Metadata) -> Account {
    Account { uid: 0, gid: 0 }
}
pub(super) fn copy_entry(source: &Path, destination: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() {
        #[cfg(unix)]
        {
            if fs::symlink_metadata(destination).is_ok() {
                remove(destination)?
            }
            std::os::unix::fs::symlink(fs::read_link(source)?, destination)?;
            return Ok(());
        }
        #[cfg(not(unix))]
        {
            return Err("Symbolic-link deployment requires Unix".into());
        }
    }
    if metadata.is_dir() {
        fs::create_dir_all(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_entry(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else if metadata.is_file() {
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?
        }
        fs::copy(source, destination)?;
    } else {
        return Err("Unsupported installation file type".into());
    }
    fs::set_permissions(destination, metadata.permissions())?;
    owner(destination, metadata_owner(&metadata))?;
    Ok(())
}
fn remove(path: &Path) -> Result<()> {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        fs::remove_dir_all(path)?
    } else {
        fs::remove_file(path)?
    }
    Ok(())
}
fn root_tree(path: &Path, account: Account) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Ok(());
    }
    owner(path, account)?;
    if metadata.is_dir() {
        mode(path, 0o755)?;
        for entry in fs::read_dir(path)? {
            root_tree(&entry?.path(), account)?;
        }
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            mode(
                path,
                if metadata.permissions().mode() & 0o111 != 0 {
                    0o755
                } else {
                    0o644
                },
            )?;
        }
    }
    Ok(())
}
fn write_new(file: &PrivateFile) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(file.mode);
    }
    let mut output = options.open(&file.path)?;
    output.write_all(&file.body)?;
    output.sync_all()?;
    // Through the open file, never the path: in a directory another account can write
    // to (a home directory), the path may be swapped for a link before these run.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        output.set_permissions(fs::Permissions::from_mode(file.mode))?;
        std::os::unix::fs::fchown(&output, Some(file.owner.uid), Some(file.owner.gid))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        mode(&file.path, file.mode)?;
        owner(&file.path, file.owner)
    }
}
impl DeploymentRepository for InstallationRepository {
    fn paths(&self) -> &InstallationPaths {
        &self.paths
    }
    fn require_fresh(&self) -> Result<()> {
        if [
            "hub.env",
            "authority.key",
            "hub/database.key",
            "agent/device.token",
            "device.json",
        ]
        .iter()
        .any(|name| self.paths.root.join(name).exists())
        {
            return Err("Existing identity detected; refusing replacement".into());
        }
        Ok(())
    }
    fn require_existing(&self, hub: &Path, device: &Path) -> Result<()> {
        if !self.paths.application.is_dir()
            || [
                self.paths.root.join("hub.env"),
                self.paths.root.join("hub/database.key"),
                self.paths.root.join("agent/device.token"),
                hub.to_owned(),
                device.to_owned(),
            ]
            .iter()
            .any(|p| !p.is_file())
        {
            return Err("Existing installation and built release required".into());
        }
        Ok(())
    }
    fn private_file(&self, file: &PrivateFile) -> Result<()> {
        write_new(file)
    }
    fn replace_private(&self, path: &Path, body: &[u8]) -> Result<()> {
        let previous = fs::symlink_metadata(path).ok();
        if previous.as_ref().is_some_and(|m| !m.is_file()) {
            return Err("Refusing nonregular configuration replacement".into());
        }
        let temporary = path.with_file_name(format!(
            "{}.upgrade-new",
            path.file_name()
                .ok_or("Missing filename")?
                .to_string_lossy()
        ));
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut output = options.open(&temporary)?;
        let result: Result<()> = (|| {
            output.write_all(body)?;
            output.sync_all()?;
            if let Some(old) = &previous {
                fs::set_permissions(&temporary, old.permissions())?;
                owner(&temporary, metadata_owner(old))?;
            }
            fs::rename(&temporary, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
    fn write_file(&self, file: &PrivateFile) -> Result<()> {
        if let Some(parent) = file.path.parent().filter(|parent| !parent.is_dir()) {
            fs::create_dir_all(parent)?;
            mode(parent, 0o755)?;
        }
        if fs::symlink_metadata(&file.path).is_ok_and(|m| !m.is_file()) {
            return Err("Refusing nonregular system file replacement".into());
        }
        let temporary = file.path.with_file_name(format!(
            "{}.fambuddy-new",
            file.path
                .file_name()
                .ok_or("Missing filename")?
                .to_string_lossy()
        ));
        let _ = fs::remove_file(&temporary);
        let result = write_new(&PrivateFile {
            path: temporary.clone(),
            ..file.clone()
        })
        .and_then(|_| Ok(fs::rename(&temporary, &file.path)?));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
    fn remove_file(&self, path: &Path) -> Result<()> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_dir() => Err("Refusing to remove a directory".into()),
            Ok(_) => Ok(fs::remove_file(path)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
    fn finalize_tls(&self, hub: Account) -> Result<()> {
        for name in ["server.key", "server.crt"] {
            let path = self.paths.root.join("hub").join(name);
            owner(&path, hub)?;
            mode(&path, 0o600)?;
        }
        mode(&self.paths.root.join("ca.crt"), 0o644)?;
        for name in ["server.csr", "server.ext"] {
            fs::remove_file(self.paths.root.join("hub").join(name))?;
        }
        Ok(())
    }
    fn create_backup(&self, release: &str) -> Result<PathBuf> {
        if release.is_empty() || !release.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Invalid backup release".into());
        }
        fs::create_dir_all(&self.paths.backups)?;
        mode(&self.paths.backups, 0o700)?;
        let path = self.paths.backups.join(release);
        fs::create_dir(&path)?;
        mode(&path, 0o700)?;
        Ok(path)
    }
    fn stage_application(&self, plan: &StageApplication) -> Result<()> {
        fs::create_dir(&plan.destination)?;
        fs::create_dir(plan.destination.join("bin"))?;
        fs::create_dir(plan.destination.join("models"))?;
        fs::copy(&plan.hub_binary, plan.destination.join("bin/fambuddy-hub"))?;
        fs::copy(
            &plan.device_binary,
            plan.destination.join("bin/fambuddy-device"),
        )?;
        mode(&plan.destination.join("bin/fambuddy-hub"), 0o755)?;
        mode(&plan.destination.join("bin/fambuddy-device"), 0o755)?;
        let admin = plan
            .repo
            .join("devices/fambuddy/linux/scripts/admin/admin.sh");
        if admin.is_file() {
            fs::copy(admin, plan.destination.join("bin/fambuddy-admin"))?;
            mode(&plan.destination.join("bin/fambuddy-admin"), 0o755)?;
        }
        // A release records its tag here; the signed updater compares against it. Local
        // builds carry none, so they are never updated automatically.
        let version = plan.repo.join("VERSION");
        if version.is_file() {
            fs::copy(version, plan.destination.join("VERSION"))?;
        }
        for (name, _) in VOICE_ARTIFACTS {
            fs::copy(
                plan.models.join(name),
                plan.destination.join("models").join(name),
            )?;
        }
        for (name, _) in VOSK_ARTIFACTS {
            let candidates = [
                plan.models.join(name),
                plan.repo.join("models").join(name),
                plan.previous
                    .as_ref()
                    .map(|p| p.join("models").join(name))
                    .unwrap_or_default(),
            ];
            if let Some(source) = candidates.iter().find(|p| p.is_dir()) {
                copy_entry(source, &plan.destination.join("models").join(name))?;
            }
        }
        // A release carries its native speech bundle; an older release without one keeps
        // the installed libraries, with any files it does ship (unit templates) on top.
        let native = plan.repo.join("target/native");
        let complete = native.join("lib/libpiper.so").is_file();
        // The native bundle: libraries, speech data and (from releases with on-device AI)
        // the llama.cpp server builds.
        for name in ["lib", "share", "libexec"] {
            let previous = plan.previous.as_ref().map(|p| p.join(name));
            if let Some(source) = previous.filter(|p| !complete && p.is_dir()) {
                copy_entry(&source, &plan.destination.join(name))?
            }
            let staged = native.join(name);
            if staged.is_dir() {
                copy_entry(&staged, &plan.destination.join(name))?
            }
        }
        if !["lib/libpiper.so", "lib/libvosk.so"]
            .iter()
            .all(|name| plan.destination.join(name).is_file())
            || !plan.destination.join("share/espeak-ng-data").is_dir()
        {
            return Err("Install the complete native Piper/Vosk/phonemizer bundle before provisioning or upgrading".into());
        }
        let display = plan.repo.join("target/device-display");
        if display.join("index.html").is_file() {
            copy_entry(&display, &plan.destination.join("display"))?;
            let desktop = plan
                .repo
                .join("devices/fambuddy/linux/desktop/fambuddy-display.desktop");
            if desktop.is_file() {
                fs::copy(
                    desktop,
                    plan.destination.join("display/fambuddy-display.desktop"),
                )?;
            }
        }
        root_tree(&plan.destination, plan.owner)
    }
    fn install_application(&self, staged: &Path) -> Result<()> {
        if self.paths.application.exists() {
            if fs::read_dir(&self.paths.application)?.next().is_some() {
                return Err("Refusing to replace a nonempty application on fresh install".into());
            }
            fs::remove_dir(&self.paths.application)?;
        }
        fs::rename(staged, &self.paths.application)?;
        Ok(())
    }
    fn backup_configuration(&self, backup: &Path) -> Result<()> {
        copy_entry(&self.paths.root, &backup.join("configuration"))
    }
    fn save_units(&self, backup: &Path, paths: &[PathBuf]) -> Result<Vec<UnitBackup>> {
        let mut saved = vec![];
        for (index, path) in paths.iter().enumerate() {
            let target = backup.join(format!("unit-{index}"));
            let existed = path.exists();
            if existed {
                copy_entry(path, &target)?
            }
            saved.push(UnitBackup {
                path: path.clone(),
                existed,
                backup: target,
            });
        }
        Ok(saved)
    }
    fn swap_application(&self, backup: &Path, staged: &Path) -> Result<()> {
        fs::rename(&self.paths.application, backup.join("application"))?;
        fs::rename(staged, &self.paths.application)?;
        Ok(())
    }
    fn apply_configuration(&self, files: &ConfigurationFiles) -> Result<()> {
        for (name, body) in files {
            if name.contains('/') || name.contains('\\') || name == ".." {
                return Err("Invalid configuration filename".into());
            }
            self.replace_private(&self.paths.root.join(name), body.as_bytes())?;
        }
        Ok(())
    }
    fn install_units(&self, repo: &Path, sources: &[(String, String)]) -> Result<()> {
        for (name, source) in sources {
            copy_entry(&repo.join(source), &self.paths.units.join(name))?;
        }
        Ok(())
    }
    fn install_dropins(&self, files: &[(PathBuf, String)]) -> Result<()> {
        for (path, body) in files {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
                mode(parent, 0o755)?;
            }
            self.replace_private(path, body.as_bytes())?;
        }
        Ok(())
    }
    fn rollback(
        &self,
        backup: &Path,
        swapped: bool,
        files: &ConfigurationFiles,
        units: &[UnitBackup],
    ) -> Result<()> {
        if swapped && self.paths.application.exists() {
            fs::rename(&self.paths.application, backup.join("failed-application"))?;
        }
        if backup.join("application").exists() {
            fs::rename(backup.join("application"), &self.paths.application)?;
        }
        copy_entry(&backup.join("configuration"), &self.paths.root)?;
        for name in files.keys() {
            if !backup.join("configuration").join(name).exists() {
                remove(&self.paths.root.join(name))?;
            }
        }
        for unit in units {
            if unit.existed {
                copy_entry(&unit.backup, &unit.path)?
            } else {
                remove(&unit.path)?;
            }
        }
        Ok(())
    }
    fn display_bundle_available(&self, repo: &Path) -> bool {
        repo.join("target/device-display/index.html").is_file()
    }
}
/// Nonblocking process-scoped upgrade lock. The descriptor stays held for its lifetime.
pub struct UpgradeLock {
    _file: File,
}
impl UpgradeLock {
    #[cfg(all(target_os = "linux", feature = "linux"))]
    fn acquire(path: &Path) -> Result<Self> {
        use std::os::fd::AsRawFd;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self { _file: file })
    }
    #[cfg(not(all(target_os = "linux", feature = "linux")))]
    fn acquire(_path: &Path) -> Result<Self> {
        Err("Upgrade locking requires the native Linux adapter".into())
    }
}

impl ModelRepository for InstallationRepository {
    fn prepare(&self, path: &Path) -> Result<()> {
        super::models::FileModelRepository.prepare(path)
    }
    fn digest(&self, path: &Path) -> Result<String> {
        super::models::FileModelRepository.digest(path)
    }
    fn model_json(&self, path: &Path) -> Result<serde_json::Value> {
        super::models::FileModelRepository.model_json(path)
    }
    fn exists(&self, path: &Path) -> bool {
        ModelRepository::exists(&super::models::FileModelRepository, path)
    }
    fn create_stage(&self, path: &Path) -> Result<PathBuf> {
        super::models::FileModelRepository.create_stage(path)
    }
    fn promote(&self, from: &Path, to: &Path) -> Result<()> {
        super::models::FileModelRepository.promote(from, to)
    }
    fn remove_stage(&self, path: &Path) -> Result<()> {
        super::models::FileModelRepository.remove_stage(path)
    }
    fn extract(&self, path: &Path, directory: &Path, name: &str) -> Result<()> {
        super::models::FileModelRepository.extract(path, directory, name)
    }
}
