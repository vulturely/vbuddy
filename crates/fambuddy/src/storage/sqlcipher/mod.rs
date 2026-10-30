//! SQLCipher infrastructure adapter.
mod database;
mod repositories;
pub use database::Store;
#[cfg(all(test, feature = "server"))]
pub(crate) use repositories::credentials::{hash, secret};
