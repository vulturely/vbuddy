//! Application models, ports, and business services.
pub use crate::protocol as contracts;
pub mod models;
pub mod ports;
pub mod services;
pub use ports::{
    administration as admin_store, onboarding as onboarding_store, provider,
    remote as remote_store, repository,
};
#[cfg(feature = "storage-sqlcipher")]
pub(crate) use services::credentials;
#[cfg(feature = "remote-relay")]
pub use services::RemoteSetup;
pub use services::{administration, Hub};
pub mod configuration {
    pub use super::ports::configuration::ConfigurationRepository;
    pub use super::services::configuration::ConfigurationService;
}
pub mod media {
    pub use crate::domain::media::*;
}

#[cfg(all(test, feature = "storage-sqlcipher"))]
mod tests;
