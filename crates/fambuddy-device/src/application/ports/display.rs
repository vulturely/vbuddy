use crate::Result;

pub struct Asset {
    pub body: Vec<u8>,
    pub content_type: &'static str,
}
pub trait AssetRepository: Send + Sync {
    fn read(&self, path: &str) -> Result<Option<Asset>>;
}

/// Saves what the screen set (volume, screen mute) on the device.
pub trait ScreenPreferencesRepository: Send + Sync {
    fn load(&self) -> Result<Option<crate::domain::display::ScreenPreferences>>;
    fn save(&self, preferences: &crate::domain::display::ScreenPreferences) -> Result<()>;
}

/// The device's speaker volume, 0 to 100.
pub trait VolumeControl: Send + Sync {
    fn get(&self) -> Result<u8>;
    fn set(&self, level: u8) -> Result<()>;
}

/// What the display socket serves: snapshots and live-view frames to read,
/// and the screen's few controls.
pub trait DisplayPort: Send + Sync {
    fn snapshot(&self) -> crate::domain::display::Snapshot;
    fn preview(&self) -> Option<Vec<u8>>;
    fn control(&self, control: crate::domain::display::ScreenControl) -> Result<()>;
    fn wifi_scan(&self) -> Result<Vec<crate::domain::network::WifiNetwork>>;
    /// Joins a network once the hub accepts the screen PIN.
    fn wifi_join(
        &self,
        join: crate::domain::network::WifiJoin,
    ) -> std::result::Result<(), crate::domain::network::JoinFailure>;
    /// Mints a one-use setup code once the hub accepts the screen PIN, rendered as the
    /// QR a parent scans. The code itself never comes back here.
    fn setup_code(
        &self,
        request: crate::domain::pairing::SetupRequest,
    ) -> std::result::Result<
        crate::domain::pairing::SetupDisplay,
        crate::domain::pairing::SetupFailure,
    >;
}
