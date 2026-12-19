use super::*;
use crate::protocol::{DeviceCommand, Settings, Speaker};
use std::time::{Duration, Instant};
use uuid::Uuid;

fn capabilities() -> DeviceCapabilities {
    DeviceCapabilities {
        on_device_transcription: true,
        enrolled_speaker_matching: true,
        local_playback: true,
        microphone_permission: true,
    }
}

fn settings(device: Uuid, muted: bool) -> Settings {
    Settings {
        device,
        muted,
        camera_enabled: false,
        captions_enabled: true,
        screen_pin_set: false,
        updates: Default::default(),
        license: Default::default(),
        ai_mode: Default::default(),
        local_ai: false,
        wake_word: "hey buddy".into(),
        screen: Default::default(),
        role: Default::default(),
        name: String::new(),
        local_ai_status: Default::default(),
        enrollment: None,
    }
}

fn ready() -> (DeviceRuntime, Uuid, Instant) {
    let device = Uuid::new_v4();
    let now = Instant::now();
    let mut runtime = DeviceRuntime::new(device);
    runtime.activate(capabilities());
    runtime.update_settings(settings(device, false), now);
    assert_eq!(runtime.take_feedback(now), Some(Feedback::Paired));
    (runtime, device, now)
}

fn recognition(text: &str, speaker: Uuid) -> LocalRecognition {
    LocalRecognition {
        text: text.into(),
        speaker: Some(speaker),
        confidence: 0.9,
        ambiguous_speaker: false,
    }
}

#[test]
fn feedback_phrases_are_fixed_and_pairing_works_while_capture_is_muted() {
    assert_eq!(Feedback::Paired.phrase(), "I am paired");
    assert_eq!(Feedback::Listening.phrase(), "I am listening now");
    let device = Uuid::new_v4();
    let now = Instant::now();
    let mut runtime = DeviceRuntime::new(device);
    runtime.activate(capabilities());
    runtime.update_settings(settings(device, true), now);
    runtime.update_settings(settings(device, true), now);
    assert!(!runtime.may_capture(now));
    assert_eq!(runtime.take_feedback(now), Some(Feedback::Paired));
    assert_eq!(runtime.take_feedback(now), None);
    runtime.update_settings(settings(device, true), now);
    assert_eq!(runtime.take_feedback(now), None);
    runtime.activate(capabilities());
    runtime.update_settings(settings(device, false), now);
    assert!(runtime.may_capture(now));
    assert_eq!(runtime.take_feedback(now), None);
    let mut replacement = DeviceRuntime::new(device);
    replacement.activate(capabilities());
    replacement.update_settings(settings(device, true), now);
    assert_eq!(replacement.take_feedback(now), Some(Feedback::Paired));
}

#[test]
fn pairing_requires_matching_authenticated_settings_and_local_playback() {
    let device = Uuid::new_v4();
    let now = Instant::now();
    let mut runtime = DeviceRuntime::new(device);
    runtime.activate(capabilities());
    assert_eq!(runtime.take_feedback(now), None);
    runtime.update_settings(settings(Uuid::new_v4(), false), now);
    assert_eq!(runtime.take_feedback(now), None);
    runtime.activate(DeviceCapabilities {
        local_playback: false,
        ..capabilities()
    });
    runtime.update_settings(settings(device, false), now);
    assert_eq!(runtime.take_feedback(now), None);
    runtime.activate(DeviceCapabilities {
        microphone_permission: false,
        ..capabilities()
    });
    runtime.update_settings(settings(device, false), now);
    assert!(!runtime.may_capture(now));
    assert_eq!(runtime.take_feedback(now), None);
    assert!(runtime
        .question(recognition("hey buddy why", Uuid::new_v4()), now)
        .is_none());
    assert_eq!(runtime.take_feedback(now), None);
    let mut replacement = DeviceRuntime::new(device);
    replacement.activate(DeviceCapabilities {
        microphone_permission: false,
        ..capabilities()
    });
    replacement.update_settings(settings(device, false), now);
    assert_eq!(replacement.take_feedback(now), Some(Feedback::Paired));
    assert!(!replacement.may_capture(now));
}

#[test]
fn disabling_feedback_discards_pending_events_without_replaying_pairing() {
    let device = Uuid::new_v4();
    let now = Instant::now();
    let speaker = Uuid::new_v4();
    let mut runtime = DeviceRuntime::new(device);
    runtime.set_feedback_enabled(false);
    runtime.activate(capabilities());
    runtime.update_settings(settings(device, false), now);
    assert!(runtime
        .question(recognition("hey buddy why", speaker), now)
        .is_some());
    assert_eq!(runtime.take_feedback(now), None);
    runtime.set_feedback_enabled(true);
    runtime.update_settings(settings(device, false), now);
    assert_eq!(runtime.take_feedback(now), None);
    runtime.question(recognition("hey buddy", speaker), now);
    assert_eq!(runtime.take_feedback(now), Some(Feedback::Listening));
    runtime.question(recognition("hey buddy", speaker), now);
    runtime.set_feedback_enabled(false);
    runtime.set_feedback_enabled(true);
    assert_eq!(runtime.take_feedback(now), None);
}

#[test]
fn simultaneous_pairing_and_repeated_wakes_keep_only_two_pending_events() {
    let device = Uuid::new_v4();
    let now = Instant::now();
    let speaker = Uuid::new_v4();
    let mut runtime = DeviceRuntime::new(device);
    runtime.activate(capabilities());
    runtime.update_settings(settings(device, false), now);
    for _ in 0..10 {
        assert!(runtime
            .question(recognition("hey buddy why", speaker), now)
            .is_some());
    }
    assert_eq!(runtime.take_feedback(now), Some(Feedback::Paired));
    assert_eq!(runtime.take_feedback(now), Some(Feedback::Listening));
    assert_eq!(runtime.take_feedback(now), None);
}

#[test]
fn wake_only_and_prefixed_questions_emit_but_followup_does_not() {
    let (mut runtime, _, now) = ready();
    let speaker = Uuid::new_v4();
    assert!(runtime
        .question(recognition("hey buddy", speaker), now)
        .is_none());
    assert_eq!(runtime.take_feedback(now), Some(Feedback::Listening));
    assert!(runtime.question(recognition("   ", speaker), now).is_none());
    assert_eq!(runtime.take_feedback(now), None);
    let command = runtime
        .question(recognition("why is it raining", speaker), now)
        .unwrap();
    assert!(matches!(command, DeviceCommand::Submit {text,..} if text == "why is it raining"));
    assert_eq!(runtime.take_feedback(now), None);
    assert!(runtime
        .question(recognition("hey buddy why", speaker), now)
        .is_some());
    assert_eq!(runtime.take_feedback(now), Some(Feedback::Listening));
}

#[test]
fn invalid_untrusted_or_nonprefixed_speech_clears_pending_listening() {
    for invalid in [
        LocalRecognition {
            speaker: None,
            ..recognition("hey buddy why", Uuid::new_v4())
        },
        recognition("hey buddy why", Uuid::nil()),
        LocalRecognition {
            confidence: 0.69,
            ..recognition("hey buddy why", Uuid::new_v4())
        },
        LocalRecognition {
            confidence: f32::NAN,
            ..recognition("hey buddy why", Uuid::new_v4())
        },
        LocalRecognition {
            ambiguous_speaker: true,
            ..recognition("hey buddy why", Uuid::new_v4())
        },
        recognition("tell hey buddy why", Uuid::new_v4()),
        recognition(&format!("hey buddy {}", "x".repeat(8_001)), Uuid::new_v4()),
    ] {
        let (mut runtime, _, now) = ready();
        runtime.question(recognition("hey buddy why", Uuid::new_v4()), now);
        assert!(runtime.question(invalid, now).is_none());
        assert_eq!(runtime.take_feedback(now), None);
    }
}

#[test]
fn listening_is_discarded_on_deactivation_mute_wrong_device_and_wake_change() {
    for invalidation in 0..5 {
        let (mut runtime, device, now) = ready();
        runtime.question(recognition("hey buddy", Uuid::new_v4()), now);
        match invalidation {
            0 => runtime.deactivate(),
            1 => runtime.update_settings(settings(device, true), now),
            2 => runtime.update_settings(settings(Uuid::new_v4(), false), now),
            3 => runtime.activate(DeviceCapabilities::default()),
            _ => {
                let mut changed = settings(device, false);
                changed.wake_word = "hello buddy".into();
                runtime.update_settings(changed, now);
            }
        }
        assert_eq!(runtime.take_feedback(now), None);
    }
}

#[test]
fn pending_feedback_expires_and_cannot_be_revived_by_a_fresh_settings_poll() {
    let (mut runtime, device, now) = ready();
    let speaker = Uuid::new_v4();
    runtime.question(recognition("hey buddy", speaker), now);
    let later = now + Duration::from_secs(2);
    assert_eq!(runtime.take_feedback(later), None);
    runtime.update_settings(settings(device, false), later);
    assert_eq!(runtime.take_feedback(later), None);
    assert!(runtime
        .question(recognition("why", speaker), later)
        .is_some());
    assert_eq!(runtime.take_feedback(later), None);
    runtime.question(recognition("hey buddy", speaker), later);
    let expired = now + Duration::from_secs(10);
    runtime.update_settings(settings(device, false), expired);
    assert!(runtime
        .question(recognition("why", speaker), expired)
        .is_none());
    assert_eq!(runtime.take_feedback(expired), None);

    let mut fresh = DeviceRuntime::new(device);
    fresh.activate(capabilities());
    fresh.update_settings(settings(device, false), now);
    assert_eq!(fresh.take_feedback(later), None);
    fresh.update_settings(settings(device, false), later);
    assert_eq!(fresh.take_feedback(later), None);
}

#[test]
fn deactivation_discards_unconsumed_pairing_without_replaying_on_resume() {
    for invalidation in 0..3 {
        let device = Uuid::new_v4();
        let now = Instant::now();
        let mut runtime = DeviceRuntime::new(device);
        runtime.activate(capabilities());
        runtime.update_settings(settings(device, false), now);
        match invalidation {
            0 => runtime.deactivate(),
            1 => runtime.update_settings(settings(Uuid::new_v4(), false), now),
            _ => runtime.activate(DeviceCapabilities {
                local_playback: false,
                ..capabilities()
            }),
        }
        assert_eq!(runtime.take_feedback(now), None);
        runtime.activate(capabilities());
        runtime.update_settings(settings(device, false), now);
        assert_eq!(runtime.take_feedback(now), None);
    }
}

#[test]
fn late_first_authenticated_settings_cannot_speak_after_deactivation() {
    let device = Uuid::new_v4();
    let now = Instant::now();
    let mut runtime = DeviceRuntime::new(device);
    runtime.activate(capabilities());
    runtime.deactivate();
    runtime.update_settings(settings(device, false), now);
    assert!(!runtime.may_capture(now));
    assert_eq!(runtime.take_feedback(now), None);
    runtime.activate(capabilities());
    runtime.update_settings(settings(device, false), now);
    assert!(runtime.may_capture(now));
    assert_eq!(runtime.take_feedback(now), None);
}

#[test]
fn invalid_vosk_input_clears_an_unconsumed_listening_event() {
    let (mut runtime, _, now) = ready();
    let voice = Speaker {
        id: Uuid::new_v4(),
        samples: vec![vec![1.0; 128]; 3],
    };
    let utterance = serde_json::json!({"text":"hey buddy","spk":vec![1.0;128],"spk_frames":150,
        "result":[{"word":"hey","conf":0.9},{"word":"buddy","conf":0.9}]});
    let voices = [voice];
    assert!(runtime
        .vosk_question(&serde_json::to_vec(&utterance).unwrap(), &voices, now)
        .is_none());
    assert_eq!(runtime.take_feedback(now), Some(Feedback::Listening));
    runtime.vosk_question(&serde_json::to_vec(&utterance).unwrap(), &voices, now);
    assert!(runtime.vosk_question(b"{}", &[], now).is_none());
    assert_eq!(runtime.take_feedback(now), None);
}
