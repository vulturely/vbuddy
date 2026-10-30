//! The Buddy's screen PIN: parents set it, the device checks it, guessing locks it.
use super::{fixture, Fixture};
use crate::{
    domain::Error,
    protocol::{DeviceCommand, Output, ParentCommand},
};
use uuid::Uuid;

async fn set_pin(f: &Fixture, token: &str, device: Uuid, pin: &str) -> Result<Output, Error> {
    f.hub
        .parent(
            token,
            ParentCommand::ConfigureScreenPin {
                device,
                pin: pin.into(),
            },
        )
        .await
}
async fn verify(f: &Fixture, pin: &str) -> Result<Output, Error> {
    f.hub
        .device(&f.token, DeviceCommand::VerifyScreenPin { pin: pin.into() })
        .await
}
fn stored(f: &Fixture) -> (Option<String>, i64, i64) {
    crate::storage::Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .db
        .query_row(
            "SELECT screen_pin,screen_pin_failures,screen_pin_locked_until FROM devices WHERE id=?1",
            [f.device.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}

#[tokio::test]
async fn only_the_family_sets_a_valid_pin_and_only_its_hash_is_kept() {
    let f = fixture().await;
    let list = || {
        f.hub
            .parent(&f.parent, ParentCommand::List { family: f.family })
    };
    assert!(!list().await.unwrap().settings[0].screen_pin_set);
    assert!(matches!(verify(&f, "1234").await, Err(Error::NoScreenPin)));
    // Devices and other households cannot set it; bad PINs are refused.
    assert!(set_pin(&f, &f.token, f.device, "1234").await.is_err());
    assert!(set_pin(&f, &f.parent, Uuid::new_v4(), "1234")
        .await
        .is_err());
    for pin in ["123", "123456789", "12a4"] {
        assert!(matches!(
            set_pin(&f, &f.parent, f.device, pin).await,
            Err(Error::Invalid)
        ));
    }
    assert!(!list().await.unwrap().settings[0].screen_pin_set);
    let set = set_pin(&f, &f.parent, f.device, "482913").await.unwrap();
    assert!(set.settings[0].screen_pin_set);
    assert!(list().await.unwrap().settings[0].screen_pin_set);
    let (hash, _, _) = stored(&f);
    let hash = hash.unwrap();
    assert!(hash.starts_with("pbkdf2-sha256$"));
    assert!(!hash.contains("482913"));
    // The device sees that a PIN is set, and the right PIN returns its normal output.
    let ok = verify(&f, "482913").await.unwrap();
    assert!(ok.settings[0].screen_pin_set);
    assert_eq!(ok.settings[0].device, f.device);
    // An empty PIN removes it.
    let cleared = set_pin(&f, &f.parent, f.device, "").await.unwrap();
    assert!(!cleared.settings[0].screen_pin_set);
    assert_eq!(stored(&f), (None, 0, 0));
    assert!(matches!(
        verify(&f, "482913").await,
        Err(Error::NoScreenPin)
    ));
}

#[tokio::test]
async fn five_wrong_pins_lock_the_screen_until_the_lock_ends_or_a_parent_resets_it() {
    let f = fixture().await;
    set_pin(&f, &f.parent, f.device, "2468").await.unwrap();
    for failures in 1..5 {
        assert!(matches!(
            verify(&f, "1357").await,
            Err(Error::WrongScreenPin)
        ));
        assert_eq!(stored(&f).1, failures);
    }
    // The right PIN in time clears the count.
    verify(&f, "2468").await.unwrap();
    assert_eq!(stored(&f).1, 0);
    for _ in 1..5 {
        assert!(verify(&f, "0000").await.is_err());
    }
    assert!(matches!(verify(&f, "0000").await, Err(Error::Locked)));
    let (_, failures, locked_until) = stored(&f);
    // The count goes on, so a next lock lasts longer.
    assert_eq!(failures, 5);
    assert!(locked_until > chrono::Utc::now().timestamp() + 290);
    // While locked even the right PIN is refused.
    assert!(matches!(verify(&f, "2468").await, Err(Error::Locked)));
    // When the lock ends the right PIN works again.
    crate::storage::Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .db
        .execute("UPDATE devices SET screen_pin_locked_until=1", [])
        .unwrap();
    verify(&f, "2468").await.unwrap();
    // A parent setting a new PIN also lifts a lock.
    for _ in 0..5 {
        assert!(verify(&f, "0000").await.is_err());
    }
    assert!(matches!(verify(&f, "2468").await, Err(Error::Locked)));
    set_pin(&f, &f.parent, f.device, "97531").await.unwrap();
    assert_eq!(stored(&f).1, 0);
    assert_eq!(stored(&f).2, 0);
    verify(&f, "97531").await.unwrap();
}
