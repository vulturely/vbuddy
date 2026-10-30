//! Basic actions with a fake clock: replies, timer lifecycle and limits, and the volume
//! and listening rules shared with the screen.
use super::{Actions, Context, Outcome, VOLUME_STEP};
use crate::domain::{
    display::ScreenControl,
    timers::{Refusal, Timers, MAX_LENGTH, MAX_TIMERS, RING_WINDOW},
};
use chrono::NaiveDate;
use fambuddy::domain::actions::{intent, Cancel, Intent};
use std::time::{Duration, Instant};

fn context(now: Instant) -> Context {
    Context {
        now,
        clock: NaiveDate::from_ymd_opt(2026, 10, 29)
            .unwrap()
            .and_hms_opt(15, 5, 0)
            .unwrap(),
        volume: Some(40),
        screen: true,
    }
}
fn said(actions: &mut Actions, request: &str, now: Instant) -> String {
    let intent = intent(request).unwrap_or_else(|| panic!("{request}"));
    actions.act(intent, &context(now)).reply
}
fn minutes(count: u64) -> Duration {
    Duration::from_secs(count * 60)
}

#[test]
fn the_time_and_date_are_read_from_the_local_clock() {
    let now = Instant::now();
    let mut actions = Actions::default();
    assert_eq!(said(&mut actions, "what time is it", now), "It is 3:05 PM.");
    assert_eq!(
        said(&mut actions, "what day is it", now),
        "Today is Thursday, October 29, 2026."
    );
    let mut morning = context(now);
    morning.clock = morning.clock.date().and_hms_opt(0, 30, 0).unwrap();
    assert_eq!(actions.act(Intent::Time, &morning).reply, "It is 12:30 AM.");
}

#[test]
fn timers_start_report_cancel_and_ring_with_a_fake_clock() {
    let start = Instant::now();
    let mut actions = Actions::default();
    assert_eq!(
        said(&mut actions, "how long is left", start),
        "There is no timer running."
    );
    assert_eq!(
        said(&mut actions, "set a timer for ten minutes", start),
        "Okay, a 10 minute timer, starting now."
    );
    let later = start + Duration::from_secs(5 * 60 + 48);
    assert_eq!(
        said(&mut actions, "how much time is left on my timer", later),
        "Your 10 minute timer has 4 minutes and 12 seconds left."
    );
    assert_eq!(
        said(&mut actions, "set a timer for 1 hour and 30 seconds", later),
        "Okay, a 1 hour and 30 second timer, starting now."
    );
    assert_eq!(
        said(&mut actions, "how long is left", later),
        "Your 10 minute timer has 4 minutes and 12 seconds left. \
         Your 1 hour and 30 second timer has 1 hour and 30 seconds left."
    );
    assert!(!actions.due(later));
    assert_eq!(actions.ring(later), None);
    // The ten-minute timer finishes first and rings once.
    let done = start + minutes(10);
    assert!(actions.due(done));
    assert_eq!(
        actions.ring(done).as_deref(),
        Some("Your 10 minute timer is done.")
    );
    assert_eq!(actions.ring(done), None);
    assert_eq!(
        said(&mut actions, "cancel the timer", done),
        "I cancelled your 1 hour and 30 second timer."
    );
    assert_eq!(
        said(&mut actions, "cancel the timer", done),
        "There is no timer to cancel."
    );
    // Several at once, up to the limit; cancel by length or all.
    for length in ["one minute", "two minutes", "an hour and a half"] {
        said(&mut actions, &format!("set a timer for {length}"), done);
    }
    assert_eq!(
        said(&mut actions, "set a timer for 5 seconds", done),
        format!("I can only keep {MAX_TIMERS} timers at once.")
    );
    assert_eq!(
        said(&mut actions, "cancel my 5 minute timer", done),
        "There is no 5 minute timer."
    );
    assert_eq!(
        said(&mut actions, "cancel the two minute timer", done),
        "I cancelled your 2 minute timer."
    );
    assert_eq!(
        said(&mut actions, "cancel all timers", done),
        "I cancelled all your timers."
    );
    assert_eq!(
        said(&mut actions, "cancel all timers", done),
        "There is no timer to cancel."
    );
    assert_eq!(
        said(&mut actions, "set a timer for twenty five hours", done),
        "Timers can be up to 24 hours."
    );
}

#[test]
fn a_finished_timer_waits_a_while_to_ring_then_is_dropped() {
    let start = Instant::now();
    let mut timers = Timers::default();
    timers.start(Duration::from_secs(30), start).unwrap();
    timers.start(Duration::from_secs(10), start).unwrap();
    assert_eq!(timers.running(start).len(), 2);
    assert_eq!(timers.running(start)[0].length, Duration::from_secs(10));
    // Finished timers count toward the limit until they ring or are dropped.
    timers.start(Duration::from_secs(1), start).unwrap();
    let finished = start + Duration::from_secs(40);
    assert!(timers.running(finished).is_empty());
    assert_eq!(
        timers.start(Duration::from_secs(1), finished),
        Err(Refusal::Full)
    );
    assert_eq!(timers.ring(finished), Some(Duration::from_secs(1)));
    // The FamBuddy could not speak for too long: the others are dropped unheard.
    let late = start + Duration::from_secs(30) + RING_WINDOW;
    assert!(!timers.due(late));
    assert_eq!(timers.ring(late), None);
    assert_eq!(timers.start(MAX_LENGTH, late), Ok(()));
    assert_eq!(
        timers.start(MAX_LENGTH + Duration::from_secs(1), late),
        Err(Refusal::TooLong)
    );
    // Cancelling skips timers that already finished.
    let mut timers = Timers::default();
    timers.start(Duration::from_secs(5), start).unwrap();
    let after = start + Duration::from_secs(6);
    assert!(timers.cancel(Cancel::Next, after).is_empty());
    assert!(timers.cancel(Cancel::All, after).is_empty());
    assert!(!timers.due(after));
}

#[test]
fn volume_follows_the_screen_rules_and_the_saved_level() {
    let now = Instant::now();
    let mut actions = Actions::default();
    let louder = actions.act(Intent::Louder, &context(now));
    assert_eq!(
        louder,
        Outcome {
            reply: "Volume 50.".into(),
            control: Some(ScreenControl::Volume(40 + VOLUME_STEP)),
        }
    );
    let quieter = actions.act(Intent::Quieter, &context(now));
    assert_eq!(quieter.control, Some(ScreenControl::Volume(30)));
    let set = actions.act(Intent::Volume(75), &context(now));
    assert_eq!(set.reply, "Volume 75.");
    assert_eq!(set.control, Some(ScreenControl::Volume(75)));
    let mut edge = context(now);
    edge.volume = Some(95);
    assert_eq!(
        actions.act(Intent::Louder, &edge).control,
        Some(ScreenControl::Volume(100))
    );
    edge.volume = Some(100);
    assert_eq!(
        actions.act(Intent::Louder, &edge),
        Outcome {
            reply: "I am already as loud as I can be.".into(),
            control: None,
        }
    );
    edge.volume = Some(5);
    assert_eq!(
        actions.act(Intent::Quieter, &edge).control,
        Some(ScreenControl::Volume(0))
    );
    edge.volume = Some(0);
    assert_eq!(actions.act(Intent::Quieter, &edge).control, None);
    edge.volume = None;
    assert_eq!(
        actions.act(Intent::Volume(20), &edge),
        Outcome {
            reply: "I can't change my volume right now.".into(),
            control: None,
        }
    );
}

#[test]
fn a_voice_may_mute_at_the_screen_but_never_unmute() {
    let now = Instant::now();
    let mut actions = Actions::default();
    let muted = actions.act(Intent::StopListening, &context(now));
    assert_eq!(muted.control, Some(ScreenControl::Mute));
    // Without a screen nobody could lift a mute made by voice, so it is refused.
    let mut headless = context(now);
    headless.screen = false;
    let refused = actions.act(Intent::StopListening, &headless);
    assert_eq!(refused.control, None);
    assert!(refused.reply.contains("A parent can mute me in the app"));
    // No request is an unmute.
    for request in [
        "unmute",
        "start listening",
        "unmute yourself",
        "stop muting",
    ] {
        assert_eq!(intent(request), None, "{request}");
    }
}

#[test]
fn calculations_are_spoken_exactly() {
    let now = Instant::now();
    let mut actions = Actions::default();
    assert_eq!(
        said(&mut actions, "what is thirty seven times forty eight", now),
        "The answer is 1776."
    );
    assert_eq!(
        said(&mut actions, "what is ten divided by zero", now),
        "You can't divide by zero, so that one has no answer."
    );
}
