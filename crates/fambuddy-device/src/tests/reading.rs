//! Reading with the camera, as the agent runs it, with a fake clock: the gate's fixed
//! sentences, one reading at a time and the rate limit, the one-time photo request and
//! its delivery, and expiry.
use super::*;

fn gate(camera: bool, licensed: bool, enabled: bool) -> Gate {
    Gate {
        camera,
        licensed,
        enabled,
    }
}

#[test]
fn reading_needs_a_camera_a_license_and_a_parent_s_permission() {
    assert_eq!(gate(true, true, true).refusal(), None);
    assert_eq!(gate(false, true, true).refusal(), Some(NO_CAMERA));
    assert_eq!(gate(false, false, false).refusal(), Some(NO_CAMERA));
    assert_eq!(gate(true, false, true).refusal(), Some(UNLICENSED));
    assert_eq!(gate(true, false, false).refusal(), Some(UNLICENSED));
    assert_eq!(gate(true, true, false).refusal(), Some(CAMERA_OFF));
    assert_eq!(
        UNREADABLE,
        "I couldn't read that. Try holding it closer and steady."
    );
    assert_eq!(CAMERA_OFF, "A parent needs to turn on my camera for that.");
    assert_eq!(
        UNLICENSED,
        "Reading needs a FamBuddy license with On-device AI."
    );
}

#[test]
fn one_photo_is_offered_after_the_cue_and_its_text_is_accepted_once() {
    let now = Instant::now();
    let mut reading = Reading::default();
    let id = reading
        .start(ReadingTask::ReadOut, "speaker", "read this", now)
        .unwrap();
    assert!(reading.active());
    // Nothing is offered before the cue was said.
    assert_eq!(reading.offer(now), None);
    // Text for a request that was never offered is ignored.
    assert_eq!(reading.deliver(&id, "The cat sat.", now), Delivery::Stale);
    assert!(reading.active());
    reading.arm("another", now);
    assert_eq!(reading.offer(now), None);
    reading.arm(&id, now);
    assert_eq!(reading.offer(now).as_deref(), Some(id.as_str()));
    // Offered again on every look until it is answered.
    assert_eq!(reading.offer(now).as_deref(), Some(id.as_str()));
    assert_eq!(
        reading.deliver("another", "The cat sat.", now),
        Delivery::Stale
    );
    assert_eq!(
        reading.deliver(&id, "The cat\nsat. |", now),
        Delivery::Read {
            request: Request {
                id: id.clone(),
                task: ReadingTask::ReadOut,
                speaker: "speaker".into(),
                request: "read this".into(),
            },
            page: "The cat sat.".into(),
        }
    );
    assert!(!reading.active());
    // Once only.
    assert_eq!(reading.deliver(&id, "The cat sat.", now), Delivery::Stale);
    assert_eq!(reading.offer(now), None);
}

#[test]
fn nothing_readable_is_said_with_the_fixed_sentence() {
    let now = Instant::now();
    let mut reading = Reading::default();
    let id = reading
        .start(ReadingTask::Help, "speaker", "solve this", now)
        .unwrap();
    reading.arm(&id, now);
    reading.offer(now);
    assert_eq!(reading.deliver(&id, " ~~ | ", now), Delivery::Unreadable);
    assert!(!reading.active());
}

#[test]
fn one_reading_at_a_time_and_at_most_one_every_interval() {
    let now = Instant::now();
    let mut reading = Reading::default();
    let id = reading
        .start(ReadingTask::ReadOut, "speaker", "read this", now)
        .unwrap();
    let later = now + MIN_INTERVAL * 2;
    assert_eq!(
        reading.start(ReadingTask::ReadOut, "speaker", "read this", later),
        Err(BUSY)
    );
    reading.arm(&id, now);
    reading.offer(now);
    reading.deliver(&id, "The cat sat.", now);
    let soon = now + MIN_INTERVAL - Duration::from_millis(1);
    assert_eq!(
        reading.start(ReadingTask::ReadOut, "speaker", "read this", soon),
        Err(BUSY)
    );
    let next = reading
        .start(
            ReadingTask::ReadOut,
            "speaker",
            "read this",
            now + MIN_INTERVAL,
        )
        .unwrap();
    assert_ne!(next, id);
    reading.cancel();
    assert!(!reading.active());
    assert_eq!(reading.deliver(&next, "The cat sat.", now), Delivery::Stale);
}

#[test]
fn a_reading_nobody_answers_in_time_ends() {
    let now = Instant::now();
    // Never picked up after the cue.
    let mut reading = Reading::default();
    let id = reading
        .start(ReadingTask::ReadOut, "speaker", "read this", now)
        .unwrap();
    assert!(!reading.expire(now + PICKUP));
    reading.arm(&id, now + Duration::from_secs(1));
    assert!(!reading.expire(now + PICKUP));
    assert!(reading.expire(now + PICKUP + Duration::from_secs(1)));
    assert!(!reading.active());
    assert!(!reading.expire(now + DEADLINE));
    // Picked up, but no text before the deadline.
    let mut reading = Reading::default();
    let id = reading
        .start(ReadingTask::ReadOut, "speaker", "read this", now)
        .unwrap();
    reading.arm(&id, now);
    reading.offer(now);
    assert!(!reading.expire(now + PICKUP * 2));
    assert_eq!(reading.offer(now + DEADLINE), None);
    assert_eq!(
        reading.deliver(&id, "The cat sat.", now + DEADLINE),
        Delivery::Stale
    );
    assert!(reading.expire(now + DEADLINE));
    assert!(!reading.active());
}
