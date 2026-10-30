use crate::domain::update::{UpdateRequest, UpdateStatus};
use std::path::Path;
pub trait StatusRepository: Send + Sync {
    fn indicator(&self, path: &Path, state: &str) -> crate::Result<()>;
    /// The root updater's last status; `None` until the updater has run.
    fn update_status(&self, path: &Path) -> crate::Result<Option<UpdateStatus>>;
    /// Leaves a request for the root updater, replacing any earlier one.
    fn update_request(&self, path: &Path, request: &UpdateRequest) -> crate::Result<()>;
}
