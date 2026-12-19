//! A device's screen and sound as the hub records them: what the device last reported,
//! and a parent's change waiting for the device to apply it. The device applies a change
//! exactly like a tap on its screen, so a parent's mute (`Settings.muted`) is untouched.
use super::Error;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenTheme {
    /// In a request: leave the theme as it is.
    #[default]
    Unspecified,
    Light,
    Dark,
}
impl ScreenTheme {
    /// The stored and wire number, matching `ScreenTheme` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }
    /// Unknown numbers read as unspecified rather than failing a whole snapshot.
    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::Unspecified,
        }
    }
}

/// A parent's change waiting for the device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRequest {
    pub id: Uuid,
    pub volume: Option<u8>,
    pub theme: ScreenTheme,
    pub unmute: bool,
}

/// The screen as the device last reported it, and any change waiting for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screen {
    pub reported: bool,
    pub volume: u8,
    pub theme: ScreenTheme,
    /// Muted at the screen; a parent's mute is kept separately.
    pub muted: bool,
    pub request: Option<ScreenRequest>,
}

impl Screen {
    /// A parent's change. It replaces any change still waiting, so the device applies
    /// only the latest; asking for nothing is refused.
    pub fn configure(
        &self,
        volume: Option<u8>,
        theme: ScreenTheme,
        unmute: bool,
    ) -> Result<Self, Error> {
        if volume.is_some_and(|level| level > 100)
            || (volume.is_none() && theme == ScreenTheme::Unspecified && !unmute)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            request: Some(ScreenRequest {
                id: Uuid::new_v4(),
                volume,
                theme,
                unmute,
            }),
            ..self.clone()
        })
    }
    /// What the device reports. Naming the waiting change's id clears it; a report from
    /// the screen itself (no id, or an older one) leaves a newer change waiting.
    pub fn report(
        &self,
        request: Option<Uuid>,
        volume: u8,
        theme: ScreenTheme,
        muted: bool,
    ) -> Result<Self, Error> {
        if volume > 100 || theme == ScreenTheme::Unspecified {
            return Err(Error::Invalid);
        }
        let applied =
            request.is_some() && self.request.as_ref().map(|waiting| waiting.id) == request;
        Ok(Self {
            reported: true,
            volume,
            theme,
            muted,
            request: if applied { None } else { self.request.clone() },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Screen, ScreenTheme};
    use crate::domain::Error;
    use uuid::Uuid;

    #[test]
    fn a_parent_change_waits_until_the_device_reports_applying_it() {
        let screen = Screen::default()
            .configure(Some(40), ScreenTheme::Dark, true)
            .unwrap();
        let waiting = screen.request.clone().unwrap();
        assert_eq!(
            (waiting.volume, waiting.theme, waiting.unmute),
            (Some(40), ScreenTheme::Dark, true)
        );
        // A change made on the screen meanwhile does not clear it.
        let tapped = screen.report(None, 70, ScreenTheme::Light, true).unwrap();
        assert_eq!(tapped.request, Some(waiting.clone()));
        assert_eq!((tapped.reported, tapped.volume), (true, 70));
        let older = tapped
            .report(Some(Uuid::new_v4()), 70, ScreenTheme::Light, true)
            .unwrap();
        assert_eq!(older.request, Some(waiting.clone()));
        let applied = older
            .report(Some(waiting.id), 40, ScreenTheme::Dark, false)
            .unwrap();
        assert_eq!(applied.request, None);
        assert_eq!(
            (applied.volume, applied.theme, applied.muted),
            (40, ScreenTheme::Dark, false)
        );
    }

    #[test]
    fn a_new_change_replaces_the_waiting_one_and_bad_values_are_refused() {
        let first = Screen::default()
            .configure(Some(10), ScreenTheme::Unspecified, false)
            .unwrap();
        let second = first.configure(None, ScreenTheme::Light, false).unwrap();
        assert_ne!(
            first.request.unwrap().id,
            second.request.clone().unwrap().id
        );
        assert_eq!(second.request.unwrap().volume, None);
        for refused in [
            Screen::default().configure(Some(101), ScreenTheme::Unspecified, false),
            Screen::default().configure(None, ScreenTheme::Unspecified, false),
            Screen::default().report(None, 101, ScreenTheme::Light, false),
            Screen::default().report(None, 50, ScreenTheme::Unspecified, false),
        ] {
            assert!(matches!(refused, Err(Error::Invalid)));
        }
        for theme in [
            ScreenTheme::Unspecified,
            ScreenTheme::Light,
            ScreenTheme::Dark,
        ] {
            assert_eq!(ScreenTheme::from_code(theme.code()), theme);
        }
        assert_eq!(ScreenTheme::from_code(9), ScreenTheme::Unspecified);
    }
}
