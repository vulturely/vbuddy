use super::*;
use crate::protocol::{DeviceCommand, Settings};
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
fn runtime() -> (DeviceRuntime, Uuid, Instant) {
    let device = Uuid::new_v4();
    let now = Instant::now();
    let mut runtime = DeviceRuntime::new(device);
    runtime.activate(capabilities());
    runtime.update_settings(
        Settings {
            device,
            muted: false,
            camera_enabled: false,
            captions_enabled: true,
            screen_pin_set: false,
            updates: Default::default(),
            license: Default::default(),
            ai_mode: Default::default(),
            local_ai: false,
            wake_word: "hey friend".into(),
            screen: Default::default(),
            role: Default::default(),
            name: String::new(),
            local_ai_status: Default::default(),
            enrollment: None,
        },
        now,
    );
    (runtime, device, now)
}
fn recognition(text: &str, speaker: Option<Uuid>) -> LocalRecognition {
    LocalRecognition {
        text: text.into(),
        speaker,
        confidence: 0.9,
        ambiguous_speaker: false,
    }
}
#[test]
fn unavailable_local_engines_and_suspended_or_stale_clients_cannot_capture() {
    let mut unavailable = DeviceRuntime::new(Uuid::new_v4());
    unavailable.activate(DeviceCapabilities::default());
    assert!(!unavailable.may_capture(Instant::now()));
    let (mut runtime, _, now) = runtime();
    assert!(runtime.may_capture(now));
    assert!(!runtime.may_capture(now + Duration::from_secs(2)));
    runtime.deactivate();
    assert!(!runtime.may_capture(now));
    runtime.activate(capabilities());
    assert!(!runtime.may_capture(now)); // New authenticated settings required after resume.
}
#[test]
fn known_speaker_and_exact_wake_prefix_produce_only_a_question() {
    let (mut runtime, _, now) = runtime();
    let speaker = Uuid::new_v4();
    assert!(runtime
        .question(recognition("hey friend why", None), now)
        .is_none());
    assert!(runtime
        .question(recognition("tell hey friend why", Some(speaker)), now)
        .is_none());
    let command = runtime
        .question(
            recognition("hey friend why is it raining", Some(speaker)),
            now,
        )
        .unwrap();
    match command {
        DeviceCommand::Submit {
            text,
            speaker: actual,
            ..
        } => {
            assert_eq!(actual, speaker);
            assert_eq!(text, "why is it raining");
        }
        _ => panic!("Only a transcript submission may leave wake recognition"),
    }
}
#[test]
fn follow_up_cannot_switch_speakers_and_wrong_device_settings_close_capture() {
    let (mut runtime, _, now) = runtime();
    assert!(runtime
        .question(recognition("hey friend", Some(Uuid::new_v4())), now)
        .is_none());
    assert!(runtime
        .question(recognition("why", Some(Uuid::new_v4())), now)
        .is_none());
    runtime.update_settings(
        Settings {
            device: Uuid::new_v4(),
            muted: false,
            camera_enabled: false,
            captions_enabled: true,
            screen_pin_set: false,
            updates: Default::default(),
            license: Default::default(),
            ai_mode: Default::default(),
            local_ai: false,
            wake_word: "hey friend".into(),
            screen: Default::default(),
            role: Default::default(),
            name: String::new(),
            local_ai_status: Default::default(),
            enrollment: None,
        },
        now,
    );
    assert!(!runtime.may_capture(now));
}

#[test]
fn revoked_native_permission_cannot_be_reused_when_resuming() {
    let (mut runtime, device, now) = runtime();
    runtime.deactivate();
    runtime.activate(DeviceCapabilities {
        microphone_permission: false,
        ..capabilities()
    });
    runtime.update_settings(
        Settings {
            device,
            muted: false,
            camera_enabled: false,
            captions_enabled: true,
            screen_pin_set: false,
            updates: Default::default(),
            license: Default::default(),
            ai_mode: Default::default(),
            local_ai: false,
            wake_word: "hey friend".into(),
            screen: Default::default(),
            role: Default::default(),
            name: String::new(),
            local_ai_status: Default::default(),
            enrollment: None,
        },
        now,
    );
    assert!(!runtime.may_capture(now));
}

#[test]
fn native_device_command_uses_the_existing_wire_contract() {
    let (mut runtime, _, now) = runtime();
    let command = runtime
        .question(recognition("hey friend hello", Some(Uuid::new_v4())), now)
        .unwrap();
    let json = serde_json::to_value(command).unwrap();
    assert_eq!(json["action"], "submit");
    assert_eq!(json["text"], "hello");
    assert!(serde_json::from_value::<DeviceCommand>(json).is_ok());
}
