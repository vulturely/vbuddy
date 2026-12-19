use super::*;
use crate::{application::repository::Repository, storage::Store};

fn configuration(label: &str) -> ProviderConfig {
    ProviderConfig {
        revision: Uuid::new_v4(),
        config: AiConfig {
            provider: "openai".into(),
            model: label.into(),
            api_key: format!("device-test-key-{label}"),
            ..Default::default()
        },
        destination: label.into(),
    }
}

#[test]
fn device_credentials_revisions_and_cancellation_are_isolated_with_legacy_fallback() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.db");
    let mut store = Store::open(&path, &[31; 32]).unwrap();
    let (family, first, _) = store.initialize().unwrap();
    let second = Uuid::new_v4();
    store
        .db
        .execute(
            "INSERT INTO devices(id,family,token_hash) VALUES(?1,?2,'second-test-token-hash')",
            params![second.to_string(), family.to_string()],
        )
        .unwrap();
    let device = |id| Device {
        id,
        family,
        muted: true,
        camera_enabled: false,
        captions_enabled: true,
        screen_pin_set: false,
        updates: Default::default(),
        license_token: None,
        ai_mode: Default::default(),
        provider_configured: false,
        wake_word: "hey buddy".into(),
        screen: Default::default(),
        name: String::new(),
        enrollment: None,
    };
    let first = device(first);
    let second = device(second);
    let legacy = configuration("legacy-family");
    store
        .db
        .execute(
            "INSERT INTO providers(id,family,config,destination) VALUES(?1,?2,?3,?4)",
            params![
                legacy.revision.to_string(),
                family.to_string(),
                serde_json::to_string(&legacy.config).unwrap(),
                legacy.destination
            ],
        )
        .unwrap();
    for device in [&first, &second] {
        assert_eq!(
            provider(&store.db, device, None).unwrap().0,
            legacy.revision
        );
        store.db.execute(
                "INSERT INTO turns(id,device,expires,stage,body,destination) VALUES(?1,?2,9999999999,'QuestionPending','{}','legacy')",
                params![Uuid::new_v4().to_string(), device.id.to_string()],
            ).unwrap();
    }
    let first_config = configuration("first");
    let transaction = store.begin().unwrap();
    transaction.save_provider(&first, &first_config).unwrap();
    transaction.commit().unwrap();
    assert_eq!(
        provider(&store.db, &first, None).unwrap().0,
        first_config.revision
    );
    assert!(provider(&store.db, &first, Some(legacy.revision)).is_err());
    assert_eq!(
        provider(&store.db, &second, Some(legacy.revision))
            .unwrap()
            .0,
        legacy.revision
    );
    let stage = |id: Uuid| {
        store
            .db
            .query_row(
                "SELECT stage FROM turns WHERE device=?1",
                params![id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
    };
    assert_eq!(stage(first.id), "Cancelled");
    assert_eq!(stage(second.id), "QuestionPending");
    let second_config = configuration("second");
    let transaction = store.begin().unwrap();
    transaction.save_provider(&second, &second_config).unwrap();
    transaction.commit().unwrap();
    assert_eq!(
        provider(&store.db, &first, None).unwrap().1.api_key,
        first_config.config.api_key
    );
    assert_eq!(
        provider(&store.db, &second, None).unwrap().1.api_key,
        second_config.config.api_key
    );
    assert!(provider(&store.db, &second, Some(first_config.revision)).is_err());
    assert!(provider(&store.db, &first, Some(second_config.revision)).is_err());
    let mut replacement = configuration("first-replacement");
    replacement.config.generation = "2".into();
    let transaction = store.begin().unwrap();
    transaction.save_provider(&first, &replacement).unwrap();
    transaction.commit().unwrap();
    assert!(provider(&store.db, &first, Some(first_config.revision)).is_err());
    assert!(provider(&store.db, &first, Some(legacy.revision)).is_err());
    drop(store);
    let store = Store::open(&path, &[31; 32]).unwrap();
    assert_eq!(
        provider(&store.db, &first, None).unwrap().0,
        replacement.revision
    );
    assert_eq!(
        provider(&store.db, &second, None).unwrap().0,
        second_config.revision
    );
    let old_revision: String = store
        .db
        .query_row(
            "SELECT id FROM providers WHERE family=?1",
            params![family.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(old_revision, legacy.revision.to_string());
}

#[test]
fn changing_provider_cancels_pending_turns_including_switch_to_parent_device_ai() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(&directory.path().join("home.db"), &[32; 32]).unwrap();
    let (family, id, _) = store.initialize().unwrap();
    let device = Device {
        id,
        family,
        muted: true,
        camera_enabled: false,
        captions_enabled: true,
        screen_pin_set: false,
        updates: Default::default(),
        license_token: None,
        ai_mode: Default::default(),
        provider_configured: false,
        wake_word: "hey buddy".into(),
        screen: Default::default(),
        name: String::new(),
        enrollment: None,
    };
    let keyed = configuration("keyed");
    let transaction = store.begin().unwrap();
    transaction.save_provider(&device, &keyed).unwrap();
    transaction.commit().unwrap();
    store.db.execute(
            "INSERT INTO turns(id,device,expires,stage,body,destination) VALUES(?1,?2,9999999999,'QuestionPending','{}','keyed')",
            params![Uuid::new_v4().to_string(), id.to_string()],
        ).unwrap();
    let parent_device = ProviderConfig {
        revision: Uuid::new_v4(),
        config: AiConfig {
            provider: crate::domain::PARENT_DEVICE.into(),
            ..Default::default()
        },
        destination: "Family AI on a parent device".into(),
    };
    let transaction = store.begin().unwrap();
    transaction.save_provider(&device, &parent_device).unwrap();
    transaction.commit().unwrap();
    let (revision, stored, _) = provider(&store.db, &device, None).unwrap();
    assert_eq!(revision, parent_device.revision);
    assert!(stored.answered_on_parent_device());
    // The device keeps no family AI key once answers come from a parent device.
    assert!(stored.api_key.is_empty());
    let stage: String = store
        .db
        .query_row(
            "SELECT stage FROM turns WHERE device=?1",
            params![id.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_ne!(
        stage, "QuestionPending",
        "in-flight turns are cancelled on provider change"
    );
}

#[test]
fn stored_vulture_providers_move_to_parent_device_ai_on_open() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.db");
    let mut store = Store::open(&path, &[32; 32]).unwrap();
    let (family, id, _) = store.initialize().unwrap();
    let vulture = AiConfig {
        provider: "vulture".into(),
        model: "family".into(),
        endpoint: "https://vulture.example".into(),
        ..Default::default()
    };
    let revision = Uuid::new_v4();
    store
        .db
        .execute(
            "INSERT INTO providers(id,family,config,destination) VALUES(?1,?2,?3,'via Vulture')",
            params![
                revision.to_string(),
                family.to_string(),
                serde_json::to_string(&vulture).unwrap()
            ],
        )
        .unwrap();
    let turn = Uuid::new_v4();
    store
        .db
        .execute(
            "INSERT INTO turns(id,device,expires,stage,body,destination) VALUES(?1,?2,9999999999,'QuestionPending','{}','via Vulture')",
            params![turn.to_string(), id.to_string()],
        )
        .unwrap();
    drop(store);
    let store = Store::open(&path, &[32; 32]).unwrap();
    let device = Device {
        id,
        family,
        muted: false,
        camera_enabled: false,
        captions_enabled: true,
        screen_pin_set: false,
        updates: Default::default(),
        license_token: None,
        ai_mode: Default::default(),
        provider_configured: false,
        wake_word: "hey buddy".into(),
        screen: Default::default(),
        name: String::new(),
        enrollment: None,
    };
    let (stored, config, destination) = provider(&store.db, &device, None).unwrap();
    assert_eq!(stored, revision);
    assert!(config.answered_on_parent_device());
    assert!(config.endpoint.is_empty() && config.model.is_empty() && config.api_key.is_empty());
    assert_eq!(destination, "Family AI on a parent device");
    assert_eq!(crate::providers::destination(&config).unwrap(), destination);
    let stage: String = store
        .db
        .query_row(
            "SELECT stage FROM turns WHERE id=?1",
            params![turn.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stage, "Cancelled");
}
