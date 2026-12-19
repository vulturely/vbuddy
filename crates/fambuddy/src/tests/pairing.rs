//! Setup codes a parent asks for at the Buddy's screen, behind the screen PIN.
use super::{fixture, Fixture};
use crate::{
    domain::{pairing::SetupScope, Error},
    protocol::ParentCommand,
};

const PIN: &str = "482913";

async fn set_pin(f: &Fixture) {
    f.hub
        .parent(
            &f.parent,
            ParentCommand::ConfigureScreenPin {
                device: f.device,
                pin: PIN.into(),
            },
        )
        .await
        .unwrap();
}

/// Counts the rows a mint would add, read straight from the database so a refusal cannot
/// hide a write.
fn rows(f: &Fixture, table: &str) -> i64 {
    crate::storage::Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .db
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[tokio::test]
async fn a_home_network_code_needs_the_screen_pin_and_then_pairs_a_parent() {
    let f = fixture().await;
    // Without a PIN set there is no presence gate, so there is no code either.
    assert!(matches!(
        f.hub
            .screen_setup_code(&f.token, PIN, SetupScope::Lan)
            .await,
        Err(Error::NoScreenPin)
    ));
    set_pin(&f).await;

    let before = rows(&f, "pairings");
    assert!(matches!(
        f.hub
            .screen_setup_code(&f.token, "000000", SetupScope::Lan)
            .await,
        Err(Error::WrongScreenPin)
    ));
    assert_eq!(rows(&f, "pairings"), before, "a wrong PIN mints nothing");

    let minted = f
        .hub
        .screen_setup_code(&f.token, PIN, SetupScope::Lan)
        .await
        .unwrap();
    assert!(minted.code.starts_with("vfp_"));
    assert_eq!(rows(&f, "pairings"), before + 1);
    // The code is the real thing: it pairs a parent exactly as the printed one does.
    let paired = f.hub.pair_phone(&minted.code).await.unwrap();
    assert!(paired.token.starts_with("vps_"));
    // One use only.
    assert!(f.hub.pair_phone(&minted.code).await.is_err());
}

#[tokio::test]
async fn a_wrong_pin_counts_toward_the_lock_and_a_locked_screen_mints_nothing() {
    let f = fixture().await;
    set_pin(&f).await;
    let before = rows(&f, "pairings");
    let mut locked = false;
    for _ in 0..8 {
        match f
            .hub
            .screen_setup_code(&f.token, "000000", SetupScope::Lan)
            .await
        {
            Err(Error::WrongScreenPin) => {}
            Err(Error::Locked) => {
                locked = true;
                break;
            }
            // Deliberately not printed: `Minted` has no `Debug`, so a secret cannot
            // reach a test log either.
            Err(other) => panic!("unexpected {other:?}"),
            Ok(_) => panic!("a wrong PIN minted a code"),
        }
    }
    assert!(locked, "guessing locks the screen");
    // Even the right PIN is refused while the lock holds, and nothing was minted.
    assert!(matches!(
        f.hub
            .screen_setup_code(&f.token, PIN, SetupScope::Lan)
            .await,
        Err(Error::Locked)
    ));
    assert_eq!(rows(&f, "pairings"), before);
}

#[tokio::test]
async fn only_the_device_itself_may_ask_its_screen_for_a_code() {
    let f = fixture().await;
    set_pin(&f).await;
    // The fixture paired two parents of its own, so count the change rather than the
    // total.
    let before = rows(&f, "pairings");
    // A parent credential is not a device credential, and neither is a guess.
    for token in [f.parent.as_str(), "vrd_not-a-device", ""] {
        assert!(f
            .hub
            .screen_setup_code(token, PIN, SetupScope::Lan)
            .await
            .is_err());
    }
    assert_eq!(rows(&f, "pairings"), before);
}

/// A Sibling is headless: there is no screen for anyone to be standing at, so there is
/// no presence to gate on and nothing to show a code on either.
#[tokio::test]
async fn a_headless_sibling_has_no_screen_to_mint_at() {
    let f = fixture().await;
    set_pin(&f).await;
    let before = rows(&f, "pairings");
    let sibling = f.hub.clone().with_role(crate::domain::buddy::Role::Sibling);
    assert!(matches!(
        sibling
            .screen_setup_code(&f.token, PIN, SetupScope::Lan)
            .await,
        Err(Error::Sibling)
    ));
    assert_eq!(rows(&f, "pairings"), before);
}

#[cfg(feature = "remote-relay")]
mod relay {
    use super::{rows, set_pin, PIN};
    use crate::{
        domain::{pairing::SetupScope, Error},
        tests::fixture,
    };

    /// Stands in for a device whose clock no time source has corrected yet.
    struct Uncorrected;
    impl crate::application::ports::clock::ClockSync for Uncorrected {
        fn synchronized(&self) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn a_relay_code_mutes_the_buddy_in_the_same_transaction_that_mints_it() {
        let f = fixture().await;
        set_pin(&f).await;
        let hub = f
            .hub
            .clone()
            .with_relay("https://vulture.example".into())
            .unwrap();
        // The fixture leaves the Buddy listening; a relay enrollment is only accepted
        // while it is muted, so the mint has to arrange that itself.
        let listed = f
            .hub
            .parent(
                &f.parent,
                crate::protocol::ParentCommand::List { family: f.family },
            )
            .await
            .unwrap();
        assert!(!listed.settings[0].muted, "the fixture starts unmuted");

        let minted = hub
            .screen_setup_code(&f.token, PIN, SetupScope::Relay)
            .await
            .unwrap();
        assert!(minted.code.starts_with("vfb1."));
        assert_eq!(rows(&f, "setup_invitations"), 1);
        let listed = f
            .hub
            .parent(
                &f.parent,
                crate::protocol::ParentCommand::List { family: f.family },
            )
            .await
            .unwrap();
        assert!(listed.settings[0].muted, "minting a relay code mutes it");
    }

    #[tokio::test]
    async fn asking_again_replaces_the_previous_code_rather_than_leaving_two_live() {
        let f = fixture().await;
        set_pin(&f).await;
        let hub = f
            .hub
            .clone()
            .with_relay("https://vulture.example".into())
            .unwrap();
        let first = hub
            .screen_setup_code(&f.token, PIN, SetupScope::Relay)
            .await
            .unwrap();
        let second = hub
            .screen_setup_code(&f.token, PIN, SetupScope::Relay)
            .await
            .unwrap();
        assert_ne!(first.code, second.code);
        assert_eq!(
            rows(&f, "setup_invitations"),
            1,
            "only the newest invitation survives"
        );
    }

    /// Away-from-home access is a paid feature, so a household without it is refused the
    /// code rather than left to discover at the relay that it cannot be redeemed. The
    /// home-network code is free and stays available.
    #[tokio::test]
    async fn a_household_without_remote_access_is_refused_a_relay_code() {
        use crate::{
            domain::license::{testing, Feature, SERVER_ALERTS},
            protocol::ParentCommand,
        };
        let f = fixture().await;
        set_pin(&f).await;
        let hub = f
            .hub
            .clone()
            .with_relay("https://vulture.example".into())
            .unwrap();
        f.hub
            .parent(
                &f.parent,
                ParentCommand::InstallLicense {
                    device: f.device,
                    token: testing::token(&[SERVER_ALERTS]),
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            hub.screen_setup_code(&f.token, PIN, SetupScope::Relay)
                .await,
            Err(Error::Unlicensed(Feature::RemoteAccess))
        ));
        assert_eq!(rows(&f, "setup_invitations"), 0);
        // Refusing early also means the Buddy was not muted on the way out.
        let listed = f
            .hub
            .parent(&f.parent, ParentCommand::List { family: f.family })
            .await
            .unwrap();
        assert!(!listed.settings[0].muted, "a refused mint mutes nothing");
        assert!(hub
            .screen_setup_code(&f.token, PIN, SetupScope::Lan)
            .await
            .is_ok());
    }

    /// A code minted against an uncorrected clock carries an absolute expiry that reads as
    /// long past the moment a time source fixes the clock, so the parent app refuses it.
    /// Refusing to mint beats minting something unusable — and it is checked before the
    /// license, because license validity is judged against the same clock.
    #[tokio::test]
    async fn an_uncorrected_clock_refuses_before_the_license_is_even_consulted() {
        let f = fixture().await;
        set_pin(&f).await;
        let hub = f
            .hub
            .clone()
            .with_relay("https://vulture.example".into())
            .unwrap()
            .with_clock_sync(std::sync::Arc::new(Uncorrected));
        assert!(matches!(
            hub.screen_setup_code(&f.token, PIN, SetupScope::Relay)
                .await,
            Err(Error::ClockNotReady)
        ));
        assert_eq!(rows(&f, "setup_invitations"), 0);
        // The home-network code does not carry its expiry anywhere, so the same clock
        // cannot spoil it and it is still available.
        assert!(hub
            .screen_setup_code(&f.token, PIN, SetupScope::Lan)
            .await
            .is_ok());
    }
}
