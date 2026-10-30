//! Basic actions the FamBuddy does itself, by voice and without any AI
//! (docs/local-ai.md, "Basic actions"): the time and date, timers, volume, listening and
//! the calculator. Replies are fixed sentences or exact results, so they are spoken at
//! once without approval; nothing here reaches a cloud. Volume and listening use the
//! screen's own controls and rules: a voice may mute the FamBuddy at its screen, never
//! lift a mute.
use crate::domain::{
    display::ScreenControl,
    timers::{Refusal, Timers, MAX_LENGTH, MAX_TIMERS},
    volume::FULL,
};
use chrono::NaiveDateTime;
use fambuddy::domain::actions::{calculation_reply, Cancel, Intent};
use std::time::{Duration, Instant};

/// How much "louder" and "quieter" change the volume.
pub const VOLUME_STEP: u8 = 10;

/// What an action needs to know about the device now.
pub struct Context {
    pub now: Instant,
    /// The local date and time.
    pub clock: NaiveDateTime,
    /// The speaker volume, when it can be read.
    pub volume: Option<u8>,
    /// The device has a screen, where a mute made by voice can be lifted again.
    pub screen: bool,
}

/// What the FamBuddy says, and the screen control to apply: a volume before speaking,
/// a mute after.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub reply: String,
    pub control: Option<ScreenControl>,
}
impl Outcome {
    fn say(reply: impl Into<String>) -> Self {
        Self {
            reply: reply.into(),
            control: None,
        }
    }
}

#[derive(Default)]
pub struct Actions {
    timers: Timers,
}

impl Actions {
    pub fn act(&mut self, intent: Intent, context: &Context) -> Outcome {
        match intent {
            Intent::Time => Outcome::say(format!("It is {}.", context.clock.format("%-I:%M %p"))),
            Intent::Date => Outcome::say(format!(
                "Today is {}.",
                context.clock.format("%A, %B %-d, %Y")
            )),
            Intent::SetTimer(length) => {
                Outcome::say(match self.timers.start(length, context.now) {
                    Ok(()) => format!("Okay, a {} timer, starting now.", label(length)),
                    Err(Refusal::TooLong) => format!(
                        "Timers can be up to {} hours.",
                        MAX_LENGTH.as_secs() / 3_600
                    ),
                    Err(Refusal::Full) => format!("I can only keep {MAX_TIMERS} timers at once."),
                })
            }
            Intent::TimeLeft => Outcome::say(self.time_left(context.now)),
            Intent::CancelTimer(which) => Outcome::say(self.cancel(which, context.now)),
            Intent::Louder | Intent::Quieter | Intent::Volume(_) => volume(intent, context.volume),
            Intent::StopListening if context.screen => Outcome {
                reply: "Okay, I will stop listening. You can turn me back on from my screen."
                    .into(),
                control: Some(ScreenControl::Mute),
            },
            Intent::StopListening => Outcome::say(
                "I can only stop listening from my screen. A parent can mute me in the app.",
            ),
            Intent::Calculate(result) => Outcome::say(calculation_reply(result)),
        }
    }

    /// What to say for the next finished timer, if one waits to ring.
    pub fn ring(&mut self, now: Instant) -> Option<String> {
        self.timers
            .ring(now)
            .map(|length| format!("Your {} timer is done.", label(length)))
    }

    /// True when a finished timer waits to ring.
    pub fn due(&mut self, now: Instant) -> bool {
        self.timers.due(now)
    }

    fn time_left(&self, now: Instant) -> String {
        let running = self.timers.running(now);
        if running.is_empty() {
            return "There is no timer running.".into();
        }
        running
            .iter()
            .map(|timer| {
                format!(
                    "Your {} timer has {} left.",
                    label(timer.length),
                    amount(timer.left)
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn cancel(&mut self, which: Cancel, now: Instant) -> String {
        match (which, self.timers.cancel(which, now).as_slice()) {
            (Cancel::Length(length), []) => format!("There is no {} timer.", label(length)),
            (_, []) => "There is no timer to cancel.".into(),
            (_, [length]) => format!("I cancelled your {} timer.", label(*length)),
            (_, _) => "I cancelled all your timers.".into(),
        }
    }
}

fn volume(intent: Intent, current: Option<u8>) -> Outcome {
    let Some(current) = current else {
        return Outcome::say("I can't change my volume right now.");
    };
    let level = match intent {
        Intent::Louder if current >= FULL => {
            return Outcome::say("I am already as loud as I can be.")
        }
        Intent::Quieter if current == 0 => return Outcome::say("I am already silent."),
        Intent::Louder => current.saturating_add(VOLUME_STEP).min(FULL),
        Intent::Quieter => current.saturating_sub(VOLUME_STEP),
        Intent::Volume(level) => level.min(FULL),
        _ => current,
    };
    Outcome {
        reply: format!("Volume {level}."),
        control: Some(ScreenControl::Volume(level)),
    }
}

/// Hours, minutes and seconds in `length`, rounded up to whole seconds.
fn parts(length: Duration) -> [(u64, &'static str); 3] {
    let seconds = length.as_secs() + u64::from(length.subsec_nanos() > 0);
    [
        (seconds / 3_600, "hour"),
        (seconds / 60 % 60, "minute"),
        (seconds % 60, "second"),
    ]
}
fn join(parts: Vec<String>) -> String {
    match parts.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => "0 seconds".into(),
    }
}
/// A timer's name: "10 minute", "1 hour and 30 minute".
fn label(length: Duration) -> String {
    join(
        parts(length)
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, unit)| format!("{count} {unit}"))
            .collect(),
    )
}
/// An amount of time: "4 minutes and 12 seconds".
fn amount(length: Duration) -> String {
    join(
        parts(length)
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, unit)| format!("{count} {unit}{}", if count == 1 { "" } else { "s" }))
            .collect(),
    )
}

#[cfg(test)]
#[path = "../../tests/actions.rs"]
mod tests;
