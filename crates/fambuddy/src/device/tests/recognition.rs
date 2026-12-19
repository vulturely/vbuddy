use super::*;
use crate::protocol::{DeviceCommand, Settings, Speaker};
use serde_json::{json, Value};
use std::time::Instant;
use uuid::Uuid;

fn utterance(text: &str) -> Value {
    json!({"text":text, "spk":vec![1.0;128], "spk_frames":150,
        "result":text.split_whitespace().map(|word|json!({"word":word,"conf":0.9})).collect::<Vec<_>>()})
}
fn known() -> Speaker {
    Speaker {
        id: Uuid::new_v4(),
        samples: vec![vec![1.0; 128]; 3],
    }
}
fn decode(value: &Value, voices: &[Speaker]) -> Option<LocalRecognition> {
    recognize_vosk(&serde_json::to_vec(value).unwrap(), voices)
}

#[test]
fn valid_local_speech_matches_enrollment_without_exporting_embedding() {
    let voice = known();
    let device = Uuid::new_v4();
    let now = Instant::now();
    let mut runtime = DeviceRuntime::new(device);
    runtime.activate(DeviceCapabilities {
        on_device_transcription: true,
        enrolled_speaker_matching: true,
        local_playback: true,
        microphone_permission: true,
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
            wake_word: "hey buddy".into(),
            screen: Default::default(),
            role: Default::default(),
            name: String::new(),
            local_ai_status: Default::default(),
            enrollment: None,
        },
        now,
    );
    let result = runtime
        .vosk_question(
            &serde_json::to_vec(&utterance("hey buddy why")).unwrap(),
            &[voice],
            now,
        )
        .unwrap();
    assert!(matches!(&result, DeviceCommand::Submit {text,..} if text=="why"));
    let wire = serde_json::to_value(result).unwrap();
    assert!(wire.get("spk").is_none());
    assert!(wire.get("audio").is_none());
}

#[test]
fn unknown_ambiguous_short_and_unconfident_speech_fail_closed() {
    let valid = utterance("hey buddy why");
    assert!(decode(&valid, &[]).is_none());
    assert!(decode(&valid, &[known(), known()]).is_none());
    for (field, value) in [
        ("spk_frames", json!(99)),
        ("spk", json!(vec![0.0; 128])),
        ("spk", json!(vec![1.0; 127])),
        ("spk", json!(vec![-1.0; 128])),
        ("text", json!("hey buddy hidden words")),
        ("result", json!([])),
    ] {
        let mut invalid = valid.clone();
        invalid[field] = value;
        assert!(decode(&invalid, &[known()]).is_none(), "{field}");
    }
    for confidence in [0.69, 1.1, -1.0] {
        let mut invalid = valid.clone();
        invalid["result"][0]["conf"] = json!(confidence);
        assert!(decode(&invalid, &[known()]).is_none());
    }
    assert!(recognize_vosk(b"{broken", &[known()]).is_none());
    assert!(recognize_vosk(&vec![b' '; 65_537], &[known()]).is_none());
}

#[test]
fn invalid_speech_cancels_pending_wake_followup() {
    let voice = known();
    let device = Uuid::new_v4();
    let now = Instant::now();
    let mut runtime = DeviceRuntime::new(device);
    runtime.activate(DeviceCapabilities {
        on_device_transcription: true,
        enrolled_speaker_matching: true,
        local_playback: true,
        microphone_permission: true,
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
            wake_word: "hey buddy".into(),
            screen: Default::default(),
            role: Default::default(),
            name: String::new(),
            local_ai_status: Default::default(),
            enrollment: None,
        },
        now,
    );
    let voices = [voice];
    assert!(runtime
        .vosk_question(
            &serde_json::to_vec(&utterance("hey buddy")).unwrap(),
            &voices,
            now
        )
        .is_none());
    assert!(runtime.vosk_question(b"{}", &voices, now).is_none());
    assert!(runtime
        .vosk_question(
            &serde_json::to_vec(&utterance("why")).unwrap(),
            &voices,
            now
        )
        .is_none());
}

#[test]
fn malformed_enrollment_and_large_finite_vectors_do_not_bypass_matching() {
    let mut voice = known();
    voice.samples = vec![vec![f64::NAN; 128]];
    assert!(decode(&utterance("hey buddy why"), &[voice]).is_none());
    let mut voice = known();
    voice.samples = vec![vec![f64::MAX; 128]];
    let mut input = utterance("hey buddy why");
    input["spk"] = json!(vec![f64::MAX; 128]);
    assert!(decode(&input, &[voice]).is_some());
}
