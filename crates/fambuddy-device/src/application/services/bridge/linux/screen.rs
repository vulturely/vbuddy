//! Keeps a parent's screen and sound changes and the screen itself in step: a change
//! waiting on the hub is applied exactly like a tap on the screen, and the screen as it
//! is now is reported whenever the hub has something else.
use crate::domain::display::{ScreenControl, Theme};
use fambuddy::grpc as wire;

/// The wire number for a theme, matching `ScreenTheme` in gateway.proto.
pub(super) fn theme_code(theme: Theme) -> i32 {
    match theme {
        Theme::Light => wire::ScreenTheme::Light as i32,
        Theme::Dark => wire::ScreenTheme::Dark as i32,
    }
}

/// The screen now: volume, theme, and a mute made at the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Now {
    pub volume: u8,
    pub theme: Theme,
    pub muted: bool,
}

/// What to do on one look: controls to apply, and whether to report (naming the
/// parent's change it applied, if any).
#[derive(Debug, Default, PartialEq)]
pub(super) struct Step {
    pub controls: Vec<ScreenControl>,
    pub request: Option<String>,
    pub report: bool,
}

/// `status` is what the hub last sent for this device; `applied` the parent change this
/// agent already applied, so a change is applied once even before the hub clears it.
pub(super) fn step(status: Option<&wire::ScreenStatus>, applied: Option<&str>, now: Now) -> Step {
    let Some(status) = status else {
        return Step::default();
    };
    // Applied here but still waiting on the hub (its report failed): report it again so
    // the hub clears it, without applying it a second time.
    if let Some(request) = status
        .request
        .as_ref()
        .filter(|request| !request.id.is_empty() && Some(request.id.as_str()) == applied)
    {
        return Step {
            controls: vec![],
            request: Some(request.id.clone()),
            report: true,
        };
    }
    if let Some(request) = status
        .request
        .as_ref()
        .filter(|request| !request.id.is_empty() && Some(request.id.as_str()) != applied)
    {
        let mut controls = vec![];
        if let Some(level) = request.volume.and_then(|level| u8::try_from(level).ok()) {
            if level <= 100 {
                controls.push(ScreenControl::Volume(level));
            }
        }
        match wire::ScreenTheme::try_from(request.theme) {
            Ok(wire::ScreenTheme::Light) => controls.push(ScreenControl::Theme(Theme::Light)),
            Ok(wire::ScreenTheme::Dark) => controls.push(ScreenControl::Theme(Theme::Dark)),
            _ => {}
        }
        if request.unmute {
            controls.push(ScreenControl::Unmute);
        }
        return Step {
            controls,
            request: Some(request.id.clone()),
            report: true,
        };
    }
    let report = !status.reported
        || status.volume != u32::from(now.volume)
        || status.theme != theme_code(now.theme)
        || status.muted != now.muted;
    Step {
        controls: vec![],
        request: None,
        report,
    }
}

#[cfg(test)]
mod tests {
    use super::{step, theme_code, Now, Step};
    use crate::domain::display::{ScreenControl, Theme};
    use fambuddy::grpc as wire;

    const NOW: Now = Now {
        volume: 70,
        theme: Theme::Light,
        muted: true,
    };
    fn status(request: Option<wire::ScreenRequest>) -> wire::ScreenStatus {
        wire::ScreenStatus {
            reported: true,
            volume: 70,
            theme: theme_code(Theme::Light),
            muted: true,
            request,
        }
    }

    #[test]
    fn a_parent_change_is_applied_once_like_a_tap_and_then_reported() {
        let request = wire::ScreenRequest {
            id: "change".into(),
            volume: Some(35),
            theme: wire::ScreenTheme::Dark as i32,
            unmute: true,
        };
        let waiting = status(Some(request));
        assert_eq!(
            step(Some(&waiting), None, NOW),
            Step {
                controls: vec![
                    ScreenControl::Volume(35),
                    ScreenControl::Theme(Theme::Dark),
                    ScreenControl::Unmute
                ],
                request: Some("change".into()),
                report: true,
            }
        );
        // Already applied but still waiting on the hub: reported again, never re-applied,
        // so a tap on the screen since then is not undone.
        let again = step(Some(&waiting), Some("change"), NOW);
        assert!(again.controls.is_empty());
        assert_eq!(again.request.as_deref(), Some("change"));
        assert!(again.report);
    }

    #[test]
    fn the_screen_is_reported_when_the_hub_has_something_else_and_never_without_the_hub() {
        assert_eq!(step(None, None, NOW), Step::default());
        assert!(!step(Some(&status(None)), None, NOW).report);
        let mut first = status(None);
        first.reported = false;
        assert!(step(Some(&first), None, NOW).report);
        for changed in [
            Now { volume: 20, ..NOW },
            Now {
                theme: Theme::Dark,
                ..NOW
            },
            Now {
                muted: false,
                ..NOW
            },
        ] {
            assert!(step(Some(&status(None)), None, changed).report);
        }
    }

    #[test]
    fn a_change_for_nothing_or_out_of_range_applies_nothing_but_is_still_acknowledged() {
        let odd = status(Some(wire::ScreenRequest {
            id: "odd".into(),
            volume: Some(400),
            theme: 9,
            unmute: false,
        }));
        let step = step(Some(&odd), None, NOW);
        assert!(step.controls.is_empty());
        assert_eq!(step.request.as_deref(), Some("odd"));
    }
}
