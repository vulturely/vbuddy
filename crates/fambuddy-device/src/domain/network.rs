//! Wi-Fi as the Buddy's screen sees it: the current network, whether the internet is
//! reachable, nearby networks, and what may be sent to join one.
use serde::{Deserialize, Serialize};

pub const MAX_NETWORKS: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Internet {
    Full,
    /// Connected, but the internet (or a sign-in page) is in the way.
    Limited,
    None,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkStatus {
    /// The Wi-Fi network in use; empty when none.
    pub ssid: String,
    pub internet: Internet,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WifiNetwork {
    pub ssid: String,
    /// Signal strength, 0 to 100.
    pub signal: u8,
    pub secure: bool,
    pub active: bool,
}

/// What the screen sends to join a network, checked before anything runs.
#[derive(Clone, PartialEq, Eq)]
pub struct WifiJoin {
    pub ssid: String,
    pub password: Option<String>,
    pub pin: String,
}
impl std::fmt::Debug for WifiJoin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WifiJoin")
            .field("ssid", &self.ssid)
            .finish_non_exhaustive()
    }
}
impl WifiJoin {
    pub fn new(ssid: &str, password: Option<&str>, pin: &str) -> crate::Result<Self> {
        if !valid_ssid(ssid) {
            return Err("Invalid network name".into());
        }
        if let Some(password) = password {
            // WPA: 8 to 63 printable ASCII characters, or a 64-digit hex key.
            let printable = (8..=63).contains(&password.len())
                && password.bytes().all(|b| (0x20..=0x7e).contains(&b));
            let hex = password.len() == 64 && password.bytes().all(|b| b.is_ascii_hexdigit());
            if !printable && !hex {
                return Err("Invalid Wi-Fi password".into());
            }
        }
        if !(4..=8).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Invalid PIN".into());
        }
        Ok(Self {
            ssid: ssid.into(),
            password: password.map(Into::into),
            pin: pin.into(),
        })
    }
}

/// 1 to 32 bytes, no control characters, and not something a command line would
/// mistake for an option.
pub fn valid_ssid(ssid: &str) -> bool {
    (1..=32).contains(&ssid.len()) && !ssid.starts_with('-') && !ssid.chars().any(char::is_control)
}

/// Why joining a network did not happen, as the screen shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JoinFailure {
    /// The PIN was wrong, or no PIN is set.
    Pin,
    /// Too many wrong PINs; try again later.
    Locked,
    /// The network refused, or could not be reached.
    Failed,
}

#[cfg(test)]
mod tests {
    use super::{valid_ssid, WifiJoin};

    #[test]
    fn checks_what_the_screen_sends() {
        assert!(WifiJoin::new("Home", Some("correct horse"), "1234").is_ok());
        assert!(WifiJoin::new("Cafe", None, "12345678").is_ok());
        assert!(WifiJoin::new("Home", Some(&"a".repeat(64)), "1234").is_ok());
        for (ssid, password, pin) in [
            ("", Some("password"), "1234"),
            ("-option", Some("password"), "1234"),
            ("bad\nname", Some("password"), "1234"),
            (&*"x".repeat(33), Some("password"), "1234"),
            ("Home", Some("short"), "1234"),
            ("Home", Some(&*"z".repeat(64)), "1234"),
            ("Home", Some("tab\tinside"), "1234"),
            ("Home", Some("password"), "123"),
            ("Home", Some("password"), "123456789"),
            ("Home", Some("password"), "12a4"),
        ] {
            assert!(
                WifiJoin::new(ssid, password, pin).is_err(),
                "{ssid:?} {pin}"
            );
        }
        assert!(valid_ssid("Café Wi-Fi"));
        let debug = format!(
            "{:?}",
            WifiJoin::new("Home", Some("secretpass"), "9876").unwrap()
        );
        assert!(!debug.contains("secretpass") && !debug.contains("9876"));
    }
}
