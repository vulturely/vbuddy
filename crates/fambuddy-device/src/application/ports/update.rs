//! Files the root updater owns or reads; repositories own modes, bounds and atomicity.
use super::deployment::DeploymentHost;
use crate::{
    domain::update::{UpdateRequest, UpdateStatus},
    Result,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub trait UpdateRepository {
    /// The installed release tag, or `None` for a build without one.
    fn installed_version(&self) -> Result<Option<String>>;
    /// The agent's request; a missing file is no request.
    fn request(&self) -> Result<Option<UpdateRequest>>;
    /// The agent's indicator state, if the agent wrote one recently.
    fn indicator(&self) -> Option<String>;
    fn store_status(&self, status: &UpdateStatus) -> Result<()>;
    /// The release that last failed to install, so automatic updates do not retry it.
    fn failed_version(&self) -> Result<Option<String>>;
    fn store_failed_version(&self, version: Option<&str>) -> Result<()>;
    /// A new root-only download directory holding an empty `bundle` directory; any
    /// earlier one is removed.
    fn staging(&self) -> Result<PathBuf>;
    fn remove_staging(&self, path: &Path) -> Result<()>;
    /// Reads a downloaded file, refusing anything larger than `limit`.
    fn read(&self, path: &Path, limit: u64) -> Result<Vec<u8>>;
    fn digest(&self, path: &Path) -> Result<String>;
    /// Gives an extracted release the installed native libraries and data, which
    /// releases do not carry.
    fn prepare_bundle(&self, bundle: &Path, application: &Path) -> Result<()>;
}

/// The updater waits for the Buddy to become idle between checks.
pub trait UpdateHost: DeploymentHost {
    /// Fails when the updater is being stopped, so a long wait ends promptly.
    fn pause(&self, duration: Duration) -> Result<()>;
}
