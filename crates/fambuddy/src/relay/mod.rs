//! Optional remote approvals. Encryption and approval execution stay on endpoints.
mod crypto;
mod models;
pub use crypto::{initialize, receive, send};
pub use models::{Binding, Enrollment, Envelope, Peer, Session};
#[cfg(test)]
mod tests;

#[allow(clippy::result_large_err)]
pub mod wire {
    tonic::include_proto!("vulture.server.v1");
}

pub mod approvals;
pub(crate) mod dispatch;
mod transport;
mod worker;
pub use transport::start;

mod onboarding;
pub use onboarding::start as start_onboarding;

mod reconciliation;
pub mod speech;
