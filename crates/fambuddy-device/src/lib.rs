//! Portable device policy; native implementations require both feature and OS gates.
pub mod adapters;
pub mod application;
pub mod cli;
pub mod domain;
pub mod repositories;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests;
