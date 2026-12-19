use super::*;
use chrono::Duration;

fn device(captions_enabled: bool) -> Device {
    Device {
        id: Uuid::new_v4(),
        family: Uuid::new_v4(),
        wake_word: "hey buddy".into(),
        muted: false,
        camera_enabled: false,
        captions_enabled,
        screen_pin_set: false,
        updates: Default::default(),
        license_token: None,
        ai_mode: Default::default(),
        provider_configured: false,
        screen: Default::default(),
        name: String::new(),
        enrollment: None,
    }
}
fn caption(device: &Device, turn: Uuid) -> Caption {
    Caption {
        device: device.id,
        turn,
        text: "Sunlight scatters in the air.".into(),
        started_at: Utc::now(),
    }
}

#[test]
fn expired_captions_are_dropped_and_switched_off_devices_are_hidden() {
    let captions = Captions::default();
    let (shown, hidden, expired) = (device(true), device(false), device(true));
    let turn = Uuid::new_v4();
    let later = Utc::now() + Duration::seconds(30);
    captions.start(caption(&shown, turn), later);
    captions.start(caption(&hidden, Uuid::new_v4()), later);
    captions.start(caption(&expired, Uuid::new_v4()), Utc::now());
    let devices = [shown, hidden, expired];
    let current = captions.shown(&devices);
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].device, devices[0].id);
    assert_eq!(current[0].turn, turn);
    // The expired caption is gone, not merely filtered.
    assert!(!captions.clear(devices[2].id));
    assert!(captions.clear(devices[1].id));
}

#[test]
fn finishing_removes_only_the_captioned_turn() {
    let captions = Captions::default();
    let shown = device(true);
    let turn = Uuid::new_v4();
    captions.start(caption(&shown, turn), Utc::now() + Duration::seconds(30));
    assert!(!captions.finish(shown.id, Uuid::new_v4()));
    assert!(!captions.finish(Uuid::new_v4(), turn));
    assert_eq!(captions.shown(std::slice::from_ref(&shown)).len(), 1);
    assert!(captions.finish(shown.id, turn));
    assert!(captions.shown(std::slice::from_ref(&shown)).is_empty());
    assert!(!captions.clear(shown.id));
}
