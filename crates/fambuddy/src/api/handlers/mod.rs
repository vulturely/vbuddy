//! gRPC request handlers; all workflows delegate to application services.
#[cfg(feature = "remote-relay")]
mod remote;
pub(super) mod service;
#[cfg(feature = "remote-relay")]
mod speech;
mod stream;
mod talk;
