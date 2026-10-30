//! Signed device updates as the hub records them: whether a parent lets the device
//! install them on its own, what the device's updater last reported, and a parent's
//! "update now". The device's root updater verifies releases; the hub only relays.
use super::Error;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    #[default]
    Unspecified,
    Current,
    Available,
    Installing,
    Failed,
}
impl UpdateState {
    /// The stored and wire number, matching `UpdateState` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::Current => 1,
            Self::Available => 2,
            Self::Installing => 3,
            Self::Failed => 4,
        }
    }
    /// Unknown numbers read as unspecified rather than failing a whole snapshot.
    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Self::Current,
            2 => Self::Available,
            3 => Self::Installing,
            4 => Self::Failed,
            _ => Self::Unspecified,
        }
    }
}

/// A device's update settings and its updater's last report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Off unless a parent turns it on.
    pub automatic: bool,
    pub installed: String,
    pub available: String,
    pub state: UpdateState,
    /// A parent asked for the available update now.
    pub requested: bool,
}

/// A release tag such as `v0.1.57` (one to four numeric parts), or empty when unknown.
pub fn version(value: &str) -> Result<(), Error> {
    if value.is_empty() {
        return Ok(());
    }
    let parts = value.strip_prefix('v').ok_or(Error::Invalid)?.split('.');
    let mut count = 0;
    for part in parts {
        count += 1;
        if count > 4
            || part.is_empty()
            || part.len() > 9
            || !part.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(Error::Invalid);
        }
    }
    Ok(())
}

impl Updates {
    /// Records what the device's updater saw. A parent's request ends once the device
    /// starts installing, fails, or already runs the available release.
    pub fn report(
        &self,
        installed: String,
        available: String,
        state: UpdateState,
    ) -> Result<Self, Error> {
        version(&installed)?;
        version(&available)?;
        let requested = self.requested
            && !matches!(state, UpdateState::Installing | UpdateState::Failed)
            && installed != available;
        Ok(Self {
            automatic: self.automatic,
            installed,
            available,
            state,
            requested,
        })
    }
    /// A parent's "update now": only meaningful while a newer release is waiting.
    pub fn request(&self) -> Result<Self, Error> {
        if self.available.is_empty()
            || self.available == self.installed
            || !matches!(self.state, UpdateState::Available | UpdateState::Failed)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            requested: true,
            ..self.clone()
        })
    }
    pub fn configure(&self, automatic: bool) -> Self {
        Self {
            automatic,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_release_tags_or_empty() {
        for valid in ["", "v1", "v0.1.57", "v1.2.3.4", "v123456789.0"] {
            assert!(version(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "0.1.57",
            "v",
            "v0..1",
            "v0.1.",
            "v1.2.3.4.5",
            "v0.1-rc1",
            "v1234567890",
            "v0.1.57 ",
            "V0.1",
            "v٣",
        ] {
            assert!(matches!(version(invalid), Err(Error::Invalid)), "{invalid}");
        }
    }

    #[test]
    fn state_codes_match_the_contract() {
        for state in [
            UpdateState::Unspecified,
            UpdateState::Current,
            UpdateState::Available,
            UpdateState::Installing,
            UpdateState::Failed,
        ] {
            assert_eq!(UpdateState::from_code(state.code()), state);
        }
        assert_eq!(UpdateState::from_code(99), UpdateState::Unspecified);
        assert_eq!(UpdateState::Failed.code(), 4);
    }

    #[test]
    fn reports_clear_a_request_once_it_is_handled() {
        let waiting = Updates {
            automatic: true,
            installed: "v0.1.1".into(),
            available: "v0.1.2".into(),
            state: UpdateState::Available,
            requested: false,
        };
        let asked = waiting.request().unwrap();
        assert!(asked.requested);
        let still = asked
            .report("v0.1.1".into(), "v0.1.2".into(), UpdateState::Available)
            .unwrap();
        assert!(still.requested && still.automatic);
        for (installed, state) in [
            ("v0.1.1", UpdateState::Installing),
            ("v0.1.1", UpdateState::Failed),
            ("v0.1.2", UpdateState::Current),
        ] {
            let done = asked
                .report(installed.into(), "v0.1.2".into(), state)
                .unwrap();
            assert!(!done.requested, "{state:?}");
            assert_eq!(done.state, state);
        }
        assert!(matches!(
            asked.report("1.0".into(), String::new(), UpdateState::Current),
            Err(Error::Invalid)
        ));
        assert!(matches!(
            asked.report(String::new(), "latest".into(), UpdateState::Current),
            Err(Error::Invalid)
        ));
    }

    #[test]
    fn update_now_needs_a_newer_release_waiting() {
        let current = Updates {
            installed: "v0.1.2".into(),
            available: "v0.1.2".into(),
            state: UpdateState::Current,
            ..Updates::default()
        };
        assert!(current.request().is_err());
        assert!(Updates::default().request().is_err());
        let failed = Updates {
            available: "v0.1.3".into(),
            state: UpdateState::Failed,
            ..current.clone()
        };
        assert!(failed.request().unwrap().requested);
        let installing = Updates {
            state: UpdateState::Installing,
            ..failed.clone()
        };
        assert!(installing.request().is_err());
        assert!(current.configure(true).automatic);
        assert!(!current.configure(true).configure(false).automatic);
    }
}
