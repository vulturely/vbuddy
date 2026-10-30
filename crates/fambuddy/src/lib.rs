//! Platform-neutral FamBuddy policy with separately compiled application adapters.
#[cfg(feature = "grpc-api")]
pub mod api;
#[cfg(feature = "application")]
pub mod application;
#[cfg(feature = "device-runtime")]
pub mod device;
pub mod domain;
pub mod protocol;
#[cfg(feature = "provider-http")]
pub mod providers;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "storage-sqlcipher")]
pub mod storage;
#[cfg(all(test, feature = "server"))]
mod tests;

#[cfg(feature = "grpc")]
pub mod grpc;

#[cfg(feature = "remote-relay")]
pub mod relay;
