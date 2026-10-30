use fambuddy_device::{
    application::{
        ports::runtime::{Notice, Output, Settings, Speaker},
        services::{
            bridge::Bridge,
            capture::{recognize, Recognized, WakeSession},
            enrollment::sample,
        },
    },
    domain::configuration::Configuration,
};
use serde_json::json;
use std::time::{Duration, Instant};
fn output(muted: bool) -> Output {
    Output {
        settings: vec![Settings {
            device: uuid::Uuid::new_v4().to_string(),
            wake_word: "hey buddy".into(),
            muted,
            camera_enabled: false,
            captions_enabled: true,
            screen_pin_set: false,
            on_device_ai: false,
            updates: Default::default(),
        }],
        ..Output::default()
    }
}
fn speaker() -> Speaker {
    Speaker {
        id: uuid::Uuid::new_v4().to_string(),
        samples: vec![vec![1.0; 128]],
    }
}
#[test]
fn paired_once_across_mute_reconnect_and_failure() {
    let now = Instant::now();
    let mut b = Bridge::new(true);
    assert_eq!(b.receive(output(true), now).unwrap(), Some(Notice::Paired));
    assert!(b.notice_allowed(Notice::Paired, now));
    assert!(!b.notice_allowed(Notice::Listening, now));
    assert!(!b.capture_allowed(now));
    b.speech_finished();
    b.fail_closed();
    assert!(!b.fresh(now));
    assert_eq!(b.receive(output(false), now).unwrap(), None);
    assert!(b.capture_allowed(now));
    assert!(!b.capture_allowed(now + Duration::from_secs(2)));
}
#[test]
fn first_busy_snapshot_suppresses_pairing_permanently() {
    for kind in 0..3 {
        let mut b = Bridge::new(true);
        let mut value = output(false);
        match kind {
            0 => value.talk = Some("live".into()),
            1 => value.authorized_playback = Some("claim".into()),
            _ => b.speaking = true,
        }
        assert_eq!(b.receive(value, Instant::now()).unwrap(), None);
        b.speech_finished();
        assert_eq!(b.receive(output(false), Instant::now()).unwrap(), None);
    }
}
#[test]
fn invalid_snapshot_revokes_authenticated_state() {
    let now = Instant::now();
    for case in 0..4 {
        let mut b = Bridge::new(false);
        b.receive(output(false), now).unwrap();
        let mut invalid = output(false);
        match case {
            0 => invalid.settings.clear(),
            1 => invalid.settings[0].device = "invalid".into(),
            2 => invalid.settings[0].device = uuid::Uuid::nil().to_string(),
            _ => invalid.settings[0].wake_word = " ".into(),
        }
        assert!(b.receive(invalid, now).is_err());
        assert!(!b.fresh(now));
        assert!(b.settings.muted);
    }
}
#[test]
fn wake_requires_enrollment_freshness_idle_and_unmuted() {
    let now = Instant::now();
    let voice = speaker();
    let mut b = Bridge::new(true);
    let mut value = output(false);
    value.voices = vec![voice.clone()];
    b.receive(value, now).unwrap();
    b.speech_finished();
    assert!(!b.wake("unknown", now));
    assert!(!b.wake(&voice.id, now + Duration::from_secs(2)));
    b.talk = Some("live".into());
    assert!(!b.wake(&voice.id, now));
    b.talk = None;
    b.authorized_playback = Some("claim".into());
    assert!(!b.wake(&voice.id, now));
    b.authorized_playback = None;
    assert!(b.wake(&voice.id, now));
    assert!(b.notice_allowed(Notice::Listening, now));
    assert!(!b.wake(&voice.id, now));
    b.speech_finished();
    b.settings.muted = true;
    assert!(!b.wake(&voice.id, now));
}
#[test]
fn silent_feedback_preserves_visual_wake_eligibility() {
    let now = Instant::now();
    let v = speaker();
    let mut b = Bridge::new(false);
    let mut value = output(false);
    value.voices = vec![v.clone()];
    assert_eq!(b.receive(value, now).unwrap(), None);
    assert!(b.wake(&v.id, now));
    assert!(!b.speaking);
    assert!(b.known_speaker(&v.id));
}
fn result() -> serde_json::Value {
    json!({"text":"hey buddy question","result":[{"word":"hey","conf":0.8},{"word":"buddy","conf":0.9},{"word":"question","conf":1.0}],"spk_frames":100,"spk":vec![1.0;128]})
}
#[test]
fn recognition_accepts_only_validated_enrolled_vectors() {
    let voice = speaker();
    let bytes = serde_json::to_vec(&result()).unwrap();
    let recognized = recognize(&bytes, std::slice::from_ref(&voice), 0.8).unwrap();
    assert_eq!(recognized.speaker, voice.id);
    assert_eq!(recognized.text, "hey buddy question");
    assert!(recognize(&bytes, &[], 0.8).is_none());
    assert!(recognize(&bytes, &[voice.clone(), speaker()], 0.8).is_none());
    assert!(recognize(&bytes, &[voice], f64::NAN).is_none());
}
#[test]
fn malformed_recognition_and_low_confidence_never_authorize() {
    let voice = speaker();
    for case in 0..9 {
        let mut value = result();
        match case {
            0 => value["text"] = json!(""),
            1 => value["spk_frames"] = json!(99),
            2 => value["spk"] = json!(vec![0.0; 128]),
            3 => value["spk"] = json!(vec![1.0; 127]),
            4 => value["result"][0]["conf"] = json!(0.69),
            5 => value["result"][0]["conf"] = json!(1.1),
            6 => value["result"][0]["word"] = json!("wrong"),
            7 => value["result"] = json!([]),
            _ => value["result"][0]["conf"] = json!(true),
        }
        assert!(recognize(
            &serde_json::to_vec(&value).unwrap(),
            std::slice::from_ref(&voice),
            0.8
        )
        .is_none());
    }
    assert!(recognize(&vec![0; 65537], &[voice], 0.8).is_none());
}
#[test]
fn wake_cue_preserves_question_and_arms_after_cue() {
    let now = Instant::now();
    let mut wake = WakeSession::default();
    let event = wake
        .accept(
            Recognized {
                speaker: "alice".into(),
                text: "Hey Buddy What time".into(),
            },
            "hey buddy",
            now,
        )
        .unwrap();
    assert!(event.cue);
    assert_eq!(event.question, "what time");
    let event = wake
        .accept(
            Recognized {
                speaker: "alice".into(),
                text: "hey buddy".into(),
            },
            "hey buddy",
            now,
        )
        .unwrap();
    assert!(event.question.is_empty());
    wake.rearm(event.speaker, event.wake_word, now + Duration::from_secs(5));
    assert!(wake
        .accept(
            Recognized {
                speaker: "alice".into(),
                text: "question".into()
            },
            "hey buddy",
            now + Duration::from_secs(12)
        )
        .is_some());
    assert!(wake
        .accept(
            Recognized {
                speaker: "alice".into(),
                text: "question".into()
            },
            "hey buddy",
            now + Duration::from_secs(12)
        )
        .is_none());
}
#[test]
fn followup_expires_or_wrong_speaker_cancels() {
    let now = Instant::now();
    let mut wake = WakeSession::default();
    wake.rearm("alice".into(), "hey buddy".into(), now);
    assert!(wake
        .accept(
            Recognized {
                speaker: "bob".into(),
                text: "question".into()
            },
            "hey buddy",
            now
        )
        .is_none());
    assert!(wake
        .accept(
            Recognized {
                speaker: "alice".into(),
                text: "question".into()
            },
            "hey buddy",
            now
        )
        .is_none());
    wake.rearm("alice".into(), "hey buddy".into(), now);
    assert!(wake
        .accept(
            Recognized {
                speaker: "alice".into(),
                text: "question".into()
            },
            "hey buddy",
            now + Duration::from_secs(8)
        )
        .is_none());
}
#[test]
fn enrollment_bounds_and_nonzero_embedding() {
    for invalid in [
        b"not JSON".as_slice(),
        b"{\"spk\":[NaN],\"spk_frames\":100}",
        b"{\"spk\":[1e999],\"spk_frames\":100}",
        b"{}",
    ] {
        assert!(sample(invalid).is_none());
    }
    assert_eq!(
        sample(&serde_json::to_vec(&result()).unwrap())
            .unwrap()
            .len(),
        128
    );
    for case in 0..3 {
        let mut value = result();
        match case {
            0 => value["spk_frames"] = json!(0),
            1 => value["spk"] = json!(vec![1.0; 127]),
            _ => value["spk"] = json!(vec![0.0; 128]),
        }
        assert!(sample(&serde_json::to_vec(&value).unwrap()).is_none());
    }
    assert!(sample(&vec![0; 65537]).is_none());
}
#[test]
fn configuration_role_defaults_and_strict_security() {
    let c: Configuration = serde_json::from_value(
        json!({"socket":"/run/fambuddy/capture.sock","microphone":"plughw:0,0"}),
    )
    .unwrap();
    c.validate().unwrap();
    assert_eq!(c.gateway, "https://127.0.0.1:5443");
    assert!(c.voice_feedback);
    for gateway in [
        "http://127.0.0.1",
        "https://example.com",
        "https://user@localhost",
        "https://localhost/path",
        "https://localhost?q=x",
        "https://localhost/#bad",
    ] {
        let mut c = c.clone();
        c.gateway = gateway.into();
        assert!(c.validate().is_err());
    }
    let mut c = c;
    c.speaker_similarity = f64::INFINITY;
    assert!(c.validate().is_err());
}

#[test]
fn removing_last_enrolled_voice_revokes_wake_without_mute_or_reconnect() {
    let now = Instant::now();
    let voice = speaker();
    let mut bridge = Bridge::new(false);
    let mut snapshot = output(false);
    snapshot.voices = vec![voice.clone()];
    bridge.receive(snapshot, now).unwrap();
    assert!(bridge.wake(&voice.id, now));
    bridge.speech_finished();
    bridge
        .receive(output(false), now + Duration::from_millis(500))
        .unwrap();
    assert!(!bridge.known_speaker(&voice.id));
    assert!(!bridge.wake(&voice.id, now + Duration::from_millis(500)));
    assert!(bridge.capture_allowed(now + Duration::from_millis(500)));
}
