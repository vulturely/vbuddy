//! Administrator workflows; repositories own storage and host adapters own OS effects.
pub mod auto;
pub mod avahi;
pub mod configuration;
pub mod firewall;
pub mod hardware;
pub mod identity;
pub mod local_ai;
pub mod models;
pub mod network;
pub mod provision;
pub mod reading;
pub mod screen;
pub mod sibling;
#[cfg(all(feature = "linux", target_os = "linux"))]
pub mod update;
pub mod upgrade;
pub mod verification;
