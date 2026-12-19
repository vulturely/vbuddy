//! Application-owned boundaries implemented by infrastructure adapters.
use super::services::policies;
use super::{contracts, models};
pub mod administration;
#[cfg(feature = "remote-relay")]
pub mod approvals;
#[cfg(feature = "remote-relay")]
pub mod clock;
pub mod configuration;
pub mod local_ai;
pub mod onboarding;
pub mod provider;
pub mod remote;
pub mod repository;
// Compatibility names used by the existing persistence contracts.
use administration as admin_store;
use onboarding as onboarding_store;
use remote as remote_store;
