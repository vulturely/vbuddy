//! Signed updates: parents switch automatic updates and ask for one now; the device
//! reports what its updater saw.
use super::{fixture, Fixture};
use crate::{
    domain::Error,
    protocol::{DeviceCommand, Output, ParentCommand, UpdateState, Updates},
};
use uuid::Uuid;

async fn report(
    f: &Fixture,
    installed: &str,
    available: &str,
    state: UpdateState,
) -> Result<Output, Error> {
    f.hub
        .device(
            &f.token,
            DeviceCommand::ReportVersions {
                installed: installed.into(),
                available: available.into(),
                state,
            },
        )
        .await
}
async fn updates(f: &Fixture) -> Updates {
    f.hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap()
        .settings
        .remove(0)
        .updates
}
fn stored(f: &Fixture) -> (bool, String, String, i64, bool) {
    crate::storage::Store::open(&f.dir.path().join("home.db"), &[7; 32])
        .unwrap()
        .db
        .query_row(
            "SELECT auto_update,installed_version,available_version,update_state,update_requested
             FROM devices WHERE id=?1",
            [f.device.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap()
}

#[tokio::test]
async fn automatic_updates_start_off_and_only_the_family_switches_them() {
    let f = fixture().await;
    assert_eq!(updates(&f).await, Updates::default());
    let configure = |token: &str, device: Uuid, automatic: bool| {
        let token = token.to_owned();
        let hub = &f.hub;
        async move {
            hub.parent(
                &token,
                ParentCommand::ConfigureUpdates { device, automatic },
            )
            .await
        }
    };
    // Devices and other households cannot switch them.
    assert!(configure(&f.token, f.device, true).await.is_err());
    assert!(configure(&f.parent, Uuid::new_v4(), true).await.is_err());
    let on = configure(&f.parent, f.device, true).await.unwrap();
    assert!(on.settings[0].updates.automatic);
    assert!(stored(&f).0);
    // The device sees the switch in its own settings.
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert!(polled.settings[0].updates.automatic);
    // Muting keeps it.
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Configure {
                device: f.device,
                wake_word: "hey buddy".into(),
                muted: true,
            },
        )
        .await
        .unwrap();
    assert!(updates(&f).await.automatic);
    let off = configure(&f.parent, f.device, false).await.unwrap();
    assert!(!off.settings[0].updates.automatic);
}

#[tokio::test]
async fn reports_are_validated_stored_and_end_a_parents_request() {
    let f = fixture().await;
    let install = || {
        f.hub
            .parent(&f.parent, ParentCommand::InstallUpdate { device: f.device })
    };
    // Nothing to install yet.
    assert!(matches!(install().await, Err(Error::Invalid)));
    for (installed, available) in [("0.1.1", ""), ("", "latest"), ("v1.2.3.4.5", "")] {
        assert!(matches!(
            report(&f, installed, available, UpdateState::Current).await,
            Err(Error::Invalid)
        ));
    }
    let reported = report(&f, "v0.1.1", "v0.1.2", UpdateState::Available)
        .await
        .unwrap();
    assert_eq!(reported.settings[0].updates.available, "v0.1.2");
    assert_eq!(
        stored(&f),
        (false, "v0.1.1".into(), "v0.1.2".into(), 2, false)
    );
    // Devices cannot ask for an update themselves, other households cannot either.
    assert!(f
        .hub
        .parent(&f.token, ParentCommand::InstallUpdate { device: f.device })
        .await
        .is_err());
    assert!(f
        .hub
        .parent(
            &f.parent,
            ParentCommand::InstallUpdate {
                device: Uuid::new_v4()
            }
        )
        .await
        .is_err());
    let asked = install().await.unwrap();
    assert!(asked.settings[0].updates.requested);
    // Still waiting: the request stays.
    let waiting = report(&f, "v0.1.1", "v0.1.2", UpdateState::Available)
        .await
        .unwrap();
    assert!(waiting.settings[0].updates.requested);
    // Installing ends it.
    let installing = report(&f, "v0.1.1", "v0.1.2", UpdateState::Installing)
        .await
        .unwrap();
    assert!(!installing.settings[0].updates.requested);
    assert_eq!(
        installing.settings[0].updates.state,
        UpdateState::Installing
    );
    assert!(install().await.is_err());
    // A failure can be retried, and failing again ends the retry.
    report(&f, "v0.1.1", "v0.1.2", UpdateState::Failed)
        .await
        .unwrap();
    assert!(install().await.unwrap().settings[0].updates.requested);
    report(&f, "v0.1.1", "v0.1.2", UpdateState::Failed)
        .await
        .unwrap();
    assert!(!updates(&f).await.requested);
    // Running the available release ends a request too.
    report(&f, "v0.1.1", "v0.1.2", UpdateState::Available)
        .await
        .unwrap();
    install().await.unwrap();
    let current = report(&f, "v0.1.2", "v0.1.2", UpdateState::Current)
        .await
        .unwrap();
    assert!(!current.settings[0].updates.requested);
    assert_eq!(
        stored(&f),
        (false, "v0.1.2".into(), "v0.1.2".into(), 1, false)
    );
    assert!(matches!(install().await, Err(Error::Invalid)));
}
