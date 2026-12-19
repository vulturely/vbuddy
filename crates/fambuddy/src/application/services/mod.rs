//! Business workflows and orchestration, independent of infrastructure adapters.
#[cfg(feature = "remote-relay")]
use super::ports::remote as remote_store;
use super::ports::{
    administration as admin_store, configuration as configuration_port,
    onboarding as onboarding_store, provider, repository,
};
use super::{contracts, models};
pub mod administration;
mod approvals;
mod audio;
mod captions;
pub mod configuration;
pub(crate) mod credentials;
mod device;
mod dispatch;
mod homework;
mod hub;
mod licensing;
mod local_ai;
#[cfg(feature = "remote-relay")]
mod onboarding;
pub(crate) mod pairing;
mod parent;
pub(super) mod policies;
mod reading;
#[cfg(feature = "remote-relay")]
mod remote;
mod routing;
mod signaling;
#[cfg(feature = "remote-relay")]
pub mod speech;
pub use hub::Hub;
#[cfg(feature = "remote-relay")]
pub use remote::RemoteSetup;
pub mod media {
    pub use crate::domain::media::*;
}
