use crate::domain::network::{NetworkStatus, WifiNetwork};

/// The device's Wi-Fi, through the system network manager.
pub trait NetworkControl: Send + Sync {
    fn status(&self) -> crate::Result<NetworkStatus>;
    fn scan(&self) -> crate::Result<Vec<WifiNetwork>>;
    /// Joins a network and keeps it for later; the password never appears in process arguments.
    fn join(&self, ssid: &str, password: Option<&str>) -> crate::Result<()>;
    /// The name this device answers to on the home network, as mDNS publishes it, so a
    /// setup QR can carry an address a parent's app can actually reach.
    fn hostname(&self) -> crate::Result<String>;
}
