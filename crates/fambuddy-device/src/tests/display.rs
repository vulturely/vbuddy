use crate::{application::services::display::DisplaySession, domain::display::*};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
fn opt_in_and_peer_policy_fail_closed() {
    assert!(!DisplayOptions::from_config(&json!({})).unwrap().enabled);
    for value in [
        json!({"display_enabled":"true"}),
        json!({"display_enabled":true}),
        json!({"display_enabled":true,"display_uid":0}),
        json!({"display_enabled":true,"display_uid":1000,"capture_uid":1000,"socket":"/run/buddy/capture.sock"}),
    ] {
        assert!(DisplayOptions::from_config(&value).is_err());
    }
    let base = json!({"display_enabled":true,"display_uid":1000,"capture_uid":103,"socket":"/run/buddy/capture.sock"});
    let options = DisplayOptions::from_config(&base).unwrap();
    assert_eq!(options.uid, Some(1000));
    assert_eq!(options.socket.to_str(), Some("/run/buddy/display.sock"));
    let mut root_uid = base.clone();
    root_uid["display_uid"] = json!(0);
    assert_eq!(DisplayOptions::from_config(&root_uid).unwrap().uid, Some(0));
    for socket in [
        "relative",
        "/other/display.sock",
        "/run/buddy/capture.sock",
        "/run/buddy/../display.sock",
    ] {
        let mut value = base.clone();
        value["display_socket"] = json!(socket);
        assert!(DisplayOptions::from_config(&value).is_err());
    }
    for (key, value) in [
        ("display_uid", json!(-1)),
        ("display_uid", json!("1000")),
        ("capture_uid", json!("103")),
        ("socket", json!("relative")),
        ("display_socket", json!(false)),
    ] {
        let mut bad = base.clone();
        bad[key] = value;
        assert!(DisplayOptions::from_config(&bad).is_err());
    }
}
#[test]
fn bounded_session_authorized_events_expiry_and_fixed_pairing() {
    let now = Instant::now();
    let mut session = DisplaySession::new(true, now);
    assert!(session.enabled());
    assert!(!session.active());
    assert!(!session.paired());
    assert_eq!(session.state(), DisplayState::Idle);
    for text in ["", "   ", &"😀".repeat(2001)] {
        session.accepted(text, now);
    }
    assert!(session.snapshot(now).messages.is_empty());
    session.listening(now);
    assert_eq!(session.state(), DisplayState::Listening);
    session.accepted("Hello", now);
    assert_eq!(session.state(), DisplayState::Waiting);
    session.speech_started("Hi there", false, now);
    assert!(session.active());
    assert_eq!(
        session.snapshot(now + Duration::from_secs(21)).state,
        DisplayState::Speaking
    );
    session.accepted("Another question", now);
    assert_eq!(session.state(), DisplayState::Speaking);
    session.speech_finished(now);
    assert_eq!(session.snapshot(now).messages.len(), 3);
    assert!(session
        .snapshot(now + Duration::from_secs(20))
        .messages
        .is_empty());
    for i in 0..12 {
        session.accepted(&i.to_string(), now);
    }
    assert_eq!(session.snapshot(now).messages.len(), 8);
    session.speech_started("I am paired", true, now);
    assert!(session.paired());
    assert_eq!(session.snapshot(now).messages.len(), 1);
    session.speech_finished(now);
    assert!(session.snapshot(now).messages.is_empty());
    session.accepted("Private", now);
    session.clear(DisplayState::Muted, now);
    assert_eq!(session.snapshot(now), Snapshot::empty(DisplayState::Muted));
    session.speech_started("", false, now);
    assert!(!session.active());
    let mut disabled = DisplaySession::new(false, now);
    disabled.listening(now);
    disabled.accepted("No", now);
    disabled.speech_started("No", true, now);
    assert_eq!(disabled.snapshot(now), Snapshot::empty(DisplayState::Idle));
}
#[test]
fn captions_off_shows_status_only_and_clears_text_already_shown() {
    let now = Instant::now();
    let mut session = DisplaySession::new(true, now);
    session.accepted("Hello", now);
    session.speech_started("Hi there", false, now);
    assert_eq!(session.snapshot(now).messages.len(), 2);
    session.captions(false);
    assert!(session.snapshot(now).messages.is_empty());
    assert_eq!(session.state(), DisplayState::Speaking);
    session.speech_finished(now);
    session.accepted("A private question", now);
    assert_eq!(session.state(), DisplayState::Waiting);
    session.speech_started("A private answer", false, now);
    assert!(session.active());
    assert_eq!(session.state(), DisplayState::Speaking);
    session.speech_started("I am paired", true, now);
    assert!(session.paired());
    let snapshot = session.snapshot(now);
    assert!(snapshot.messages.is_empty());
    assert_eq!(snapshot.state, DisplayState::Speaking);
    session.speech_finished(now);
    session.captions(true);
    session.accepted("Shown again", now);
    assert_eq!(session.snapshot(now).messages[0].text, "Shown again");
}
#[test]
fn strict_snapshot_schema_and_utf8_bounds() {
    let base = json!({"version":2,"state":"speaking","messages":[{"id":"one","role":"buddy","text":"<script>not HTML</script>"}],"wake_word":"hey buddy","volume":40,"mute":"none","camera":"watching","preview":true,"network":{"ssid":"Home","internet":"full","pin_set":true},"theme":"dark"});
    assert_eq!(
        Snapshot::decode(&serde_json::to_vec(&base).unwrap())
            .unwrap()
            .messages[0]
            .text,
        "<script>not HTML</script>"
    );
    for state in ["muted", "offline", "live"] {
        let mut v = base.clone();
        v["state"] = json!(state);
        assert!(Snapshot::decode(&serde_json::to_vec(&v).unwrap())
            .unwrap()
            .messages
            .is_empty());
    }
    let decoded = Snapshot::decode(&serde_json::to_vec(&base).unwrap()).unwrap();
    assert_eq!(decoded.camera, CameraState::Watching);
    assert_eq!(decoded.mute, MuteSource::None);
    for (key, value) in [
        ("version", json!(1)),
        ("state", json!("thinking")),
        ("messages", json!(null)),
        ("extra", json!(true)),
        ("wake_word", json!("x".repeat(65))),
        ("volume", json!(101)),
        ("mute", json!("child")),
        ("camera", json!("recording")),
        ("preview", json!("yes")),
        (
            "network",
            json!({"ssid":"-bad","internet":"full","pin_set":true}),
        ),
        (
            "network",
            json!({"ssid":"Home","internet":"maybe","pin_set":true}),
        ),
        ("network", json!({"ssid":"Home","internet":"full"})),
        ("theme", json!("blue")),
    ] {
        let mut v = base.clone();
        v[key] = value;
        assert!(Snapshot::decode(&serde_json::to_vec(&v).unwrap()).is_err());
    }
    for (key, value) in [
        ("id", json!("")),
        ("id", json!("x".repeat(129))),
        ("role", json!("admin")),
        ("text", json!("😀".repeat(2001))),
        ("extra", json!(false)),
    ] {
        let mut v = base.clone();
        v["messages"][0][key] = value;
        assert!(Snapshot::decode(&serde_json::to_vec(&v).unwrap()).is_err());
    }
    let mut duplicate = base.clone();
    duplicate["messages"] = json!([base["messages"][0], base["messages"][0]]);
    assert!(Snapshot::decode(&serde_json::to_vec(&duplicate).unwrap()).is_err());
    duplicate["messages"] = json!(vec![base["messages"][0].clone(); 9]);
    assert!(Snapshot::decode(&serde_json::to_vec(&duplicate).unwrap()).is_err());
    assert!(Snapshot::decode(&vec![b' '; MAX_SNAPSHOT_BYTES + 1]).is_err());
    assert!(Snapshot::decode(b"invalid").is_err());
    let now = Instant::now();
    let mut session = DisplaySession::new(true, now);
    for _ in 0..8 {
        session.accepted(&"\u{0001}".repeat(8000), now);
    }
    let snapshot = session.snapshot(now);
    assert!(serde_json::to_vec(&snapshot).unwrap().len() < MAX_SNAPSHOT_BYTES);
    assert!(!snapshot.messages.is_empty());
}

#[test]
fn viewer_service_validates_asset_names_before_repository_access() {
    use crate::application::{
        ports::display::{Asset, AssetRepository},
        services::display::ViewerContent,
    };
    use std::sync::{Arc, Mutex};
    struct Assets(Mutex<Vec<String>>);
    impl AssetRepository for Assets {
        fn read(&self, path: &str) -> crate::Result<Option<Asset>> {
            self.0.lock().unwrap().push(path.to_owned());
            if path == "failure" {
                return Err("storage failure".into());
            }
            Ok(Some(Asset {
                body: b"asset".to_vec(),
                content_type: "text/plain",
            }))
        }
    }
    let repository = Arc::new(Assets(Mutex::new(Vec::new())));
    let service = ViewerContent::new(repository.clone());
    for name in [
        "",
        "/index.html",
        "../private",
        "assets/../private",
        "bad\\path",
        "bad\0path",
    ] {
        assert!(service.asset(name).unwrap().is_none());
    }
    assert!(repository.0.lock().unwrap().is_empty());
    assert_eq!(
        service.asset("assets/buddy.js").unwrap().unwrap().body,
        b"asset"
    );
    assert!(service.asset("failure").is_err());
    assert_eq!(
        *repository.0.lock().unwrap(),
        ["assets/buddy.js", "failure"]
    );
}
