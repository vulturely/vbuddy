use super::Store;
use crate::application::repository::Repository;

#[test]
fn captions_column_is_added_on_by_default_once_and_keeps_saved_choices() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.db");
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let (_, device, _) = store.initialize().unwrap();
    // A database from before captions existed.
    store
        .db
        .execute("ALTER TABLE devices DROP COLUMN captions_enabled", [])
        .unwrap();
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    {
        let transaction = store.begin().unwrap();
        assert!(transaction.device(device).unwrap().captions_enabled);
        transaction.store_captions(device, false).unwrap();
        transaction.commit().unwrap();
    }
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let transaction = store.begin().unwrap();
    assert!(!transaction.device(device).unwrap().captions_enabled);
}

#[test]
fn screen_pin_columns_are_added_unset_and_store_hash_and_attempts() {
    use crate::domain::screen_pin::Attempts;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.db");
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let (_, device, _) = store.initialize().unwrap();
    // A database from before screen PINs existed.
    for column in [
        "screen_pin",
        "screen_pin_failures",
        "screen_pin_locked_until",
    ] {
        store
            .db
            .execute(&format!("ALTER TABLE devices DROP COLUMN {column}"), [])
            .unwrap();
    }
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    {
        let transaction = store.begin().unwrap();
        assert!(!transaction.device(device).unwrap().screen_pin_set);
        assert!(transaction.screen_pin(device).unwrap().is_none());
        transaction
            .store_screen_pin(device, Some("pbkdf2-sha256$1$a$b"))
            .unwrap();
        let attempts = Attempts {
            failures: 3,
            locked_until: 77,
        };
        transaction
            .store_screen_pin_attempts(device, &attempts)
            .unwrap();
        transaction.commit().unwrap();
    }
    drop(store);
    // Reopening keeps the saved PIN and its attempts.
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let transaction = store.begin().unwrap();
    assert!(transaction.device(device).unwrap().screen_pin_set);
    let record = transaction.screen_pin(device).unwrap().unwrap();
    assert_eq!(record.hash, "pbkdf2-sha256$1$a$b");
    assert_eq!(
        record.attempts,
        Attempts {
            failures: 3,
            locked_until: 77
        }
    );
    // Replacing the PIN resets attempts; clearing it removes it.
    transaction.store_screen_pin(device, Some("other")).unwrap();
    let record = transaction.screen_pin(device).unwrap().unwrap();
    assert_eq!(record.attempts, Attempts::default());
    transaction.store_screen_pin(device, None).unwrap();
    assert!(transaction.screen_pin(device).unwrap().is_none());
    assert!(!transaction.device(device).unwrap().screen_pin_set);
    assert!(matches!(
        transaction.screen_pin(uuid::Uuid::new_v4()),
        Err(crate::domain::Error::Forbidden)
    ));
}

#[test]
fn update_columns_are_added_off_and_keep_saved_reports() {
    use crate::domain::updates::{UpdateState, Updates};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.db");
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let (_, device, _) = store.initialize().unwrap();
    // A database from before signed updates existed.
    for column in [
        "auto_update",
        "installed_version",
        "available_version",
        "update_state",
        "update_requested",
    ] {
        store
            .db
            .execute(&format!("ALTER TABLE devices DROP COLUMN {column}"), [])
            .unwrap();
    }
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let saved = Updates {
        automatic: true,
        installed: "v0.1.4".into(),
        available: "v0.1.5".into(),
        state: UpdateState::Available,
        requested: true,
    };
    {
        let transaction = store.begin().unwrap();
        assert_eq!(
            transaction.device(device).unwrap().updates,
            Updates::default()
        );
        transaction.store_updates(device, &saved).unwrap();
        transaction.commit().unwrap();
    }
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let transaction = store.begin().unwrap();
    assert_eq!(transaction.device(device).unwrap().updates, saved);
}

#[test]
fn voice_label_columns_are_added_unlabelled_and_keep_saved_labels() {
    use crate::domain::asker::{AskerRole, VoiceLabel};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.db");
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let (_, device, _) = store.initialize().unwrap();
    let speaker = store.enroll(device, vec![vec![1.0; 128]; 3]).unwrap();
    // A database from before voices were labelled.
    for column in ["label_name", "label_role"] {
        store
            .db
            .execute(&format!("ALTER TABLE speakers DROP COLUMN {column}"), [])
            .unwrap();
    }
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    {
        let transaction = store.begin().unwrap();
        let labels = transaction.voice_labels(device).unwrap();
        assert_eq!(labels.len(), 1);
        assert_eq!(
            (labels[0].speaker, labels[0].name.as_str(), labels[0].role),
            (speaker, "", AskerRole::Unspecified)
        );
        let label = VoiceLabel::new("Maya", AskerRole::Child).unwrap();
        transaction
            .store_voice_label(device, speaker, &label)
            .unwrap();
        assert!(matches!(
            transaction.store_voice_label(device, uuid::Uuid::new_v4(), &label),
            Err(crate::domain::Error::Forbidden)
        ));
        assert!(matches!(
            transaction.store_voice_label(uuid::Uuid::new_v4(), speaker, &label),
            Err(crate::domain::Error::Forbidden)
        ));
        transaction.commit().unwrap();
    }
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let transaction = store.begin().unwrap();
    let labels = transaction.voice_labels(device).unwrap();
    assert_eq!(
        (labels[0].name.as_str(), labels[0].role),
        ("Maya", AskerRole::Child)
    );
    // Labels are per device: another device lists none of them.
    assert!(transaction
        .voice_labels(uuid::Uuid::new_v4())
        .unwrap()
        .is_empty());
}

#[test]
fn license_column_is_added_empty_and_keeps_a_stored_token() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.db");
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let (_, device, _) = store.initialize().unwrap();
    // A database from before licenses existed.
    store
        .db
        .execute("ALTER TABLE devices DROP COLUMN license", [])
        .unwrap();
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    {
        let transaction = store.begin().unwrap();
        assert_eq!(transaction.device(device).unwrap().license_token, None);
        transaction
            .store_license(device, Some("signed.token.here"))
            .unwrap();
        transaction.commit().unwrap();
    }
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    {
        let transaction = store.begin().unwrap();
        assert_eq!(
            transaction.device(device).unwrap().license_token.as_deref(),
            Some("signed.token.here")
        );
        transaction.store_license(device, None).unwrap();
        transaction.commit().unwrap();
    }
    let transaction = store.begin().unwrap();
    assert_eq!(transaction.device(device).unwrap().license_token, None);
}

#[test]
fn ai_mode_column_is_added_unspecified_and_keeps_a_choice() {
    use crate::domain::local_ai::AiMode;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.db");
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let (_, device, _) = store.initialize().unwrap();
    // A database from before AI modes existed.
    store
        .db
        .execute("ALTER TABLE devices DROP COLUMN ai_mode", [])
        .unwrap();
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    {
        let transaction = store.begin().unwrap();
        let stored = transaction.device(device).unwrap();
        assert_eq!(stored.ai_mode, AiMode::Unspecified);
        assert!(!stored.provider_configured);
        transaction
            .store_ai_mode(device, AiMode::CloudOnly)
            .unwrap();
        transaction.commit().unwrap();
    }
    drop(store);
    let mut store = Store::open(&path, &[9; 32]).unwrap();
    let transaction = store.begin().unwrap();
    assert_eq!(
        transaction.device(device).unwrap().ai_mode,
        AiMode::CloudOnly
    );
}
