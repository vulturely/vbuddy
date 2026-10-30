// Keep tonic::Status signatures at the transport boundary, outside the domain.
#![allow(clippy::result_large_err)]
mod codecs;
mod handlers;
mod origin;
mod router;
pub use origin::app_origins;
pub use router::router;
