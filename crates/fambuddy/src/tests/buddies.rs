//! Buddy names and the headless Sibling role (docs/buddy-mesh.md).
use super::{fixture, store, Fixture};
use crate::{
    domain::{
        buddy::{self, Role},
        local_ai::AiMode,
        Error,
    },
    protocol::{DeviceCommand, Output, ParentCommand},
};
use rusqlite::params;
use uuid::Uuid;

async fn list(f: &Fixture) -> Output {
    f.hub
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap()
}
fn rename(device: Uuid, name: &str) -> ParentCommand {
    ParentCommand::Rename {
        device,
        name: name.into(),
    }
}
fn message<T>(result: Result<T, Error>) -> Option<String> {
    result.err().map(|error| error.to_string())
}

#[tokio::test]
async fn parents_name_a_buddy_and_every_snapshot_shows_it() {
    let f = fixture().await;
    let before = list(&f).await;
    assert_eq!(before.settings[0].name, "");
    assert_eq!(before.settings[0].role, Role::Buddy);
    f.hub
        .parent(&f.parent, rename(f.device, "  Atlas  "))
        .await
        .unwrap();
    assert_eq!(list(&f).await.settings[0].name, "Atlas");
    // The device sees its own name too, as in every settings snapshot.
    let polled = f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(polled.settings[0].name, "Atlas");
    // Renaming to the same name in another case is the same Buddy, so it is allowed.
    f.hub
        .parent(&f.parent, rename(f.device, "ATLAS"))
        .await
        .unwrap();
    assert_eq!(list(&f).await.settings[0].name, "ATLAS");
}

#[tokio::test]
async fn names_are_checked_and_unique_in_the_family_whatever_the_case() {
    let f = fixture().await;
    let invalid = Some(Error::InvalidName.to_string());
    for name in ["", "   ", "Tab\tname", "line\nbreak", &"x".repeat(41)] {
        assert_eq!(
            message(f.hub.parent(&f.parent, rename(f.device, name)).await),
            invalid,
            "{name:?}"
        );
    }
    // Forty characters, counted as characters rather than bytes, are fine.
    let long = "é".repeat(40);
    f.hub
        .parent(&f.parent, rename(f.device, &long))
        .await
        .unwrap();
    // A second Buddy in the family, named "Atlas".
    let other = Uuid::new_v4();
    {
        let store = store::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
        store
            .db
            .execute(
                "INSERT INTO devices(id,family,token_hash,name) VALUES(?1,?2,?3,'Atlas')",
                params![
                    other.to_string(),
                    f.family.to_string(),
                    store::hash(&store::secret("vrd_"), "vrd_").unwrap()
                ],
            )
            .unwrap();
    }
    assert_eq!(
        message(f.hub.parent(&f.parent, rename(f.device, " atlas")).await),
        Some(Error::NameTaken.to_string())
    );
    f.hub
        .parent(&f.parent, rename(f.device, "Atlas Jr"))
        .await
        .unwrap();
    // The name is display text: renaming never changes who the device is.
    let snapshot = list(&f).await;
    let named: Vec<_> = snapshot
        .settings
        .iter()
        .map(|s| (s.device, s.name.as_str()))
        .collect();
    assert!(named.contains(&(f.device, "Atlas Jr")));
    assert!(named.contains(&(other, "Atlas")));
}

#[tokio::test]
async fn a_sibling_refuses_everything_that_needs_a_microphone_speaker_camera_or_screen() {
    let f = fixture().await;
    let sibling = f.hub.clone().with_role(Role::Sibling);
    let refused = Some(Error::Sibling.to_string());
    let device = f.device;
    let commands = vec![
        ParentCommand::Configure {
            device,
            wake_word: "hey buddy".into(),
            muted: false,
        },
        ParentCommand::ConfigureCamera {
            device,
            enabled: true,
        },
        ParentCommand::ConfigureCaptions {
            device,
            enabled: true,
        },
        ParentCommand::ConfigureScreenPin {
            device,
            pin: "1234".into(),
        },
        ParentCommand::ConfigureUpdates {
            device,
            automatic: true,
        },
        ParentCommand::InstallUpdate { device },
        ParentCommand::ConfigureScreen {
            device,
            volume: Some(5),
            theme: Default::default(),
            unmute: false,
        },
        ParentCommand::LabelVoice {
            device,
            speaker: f.child,
            name: "Sam".into(),
            role: crate::domain::asker::AskerRole::Child,
        },
        ParentCommand::RemoveVoice {
            device,
            speaker: f.child,
        },
        ParentCommand::Announce {
            device,
            text: "Dinner".into(),
        },
        ParentCommand::Ask {
            device,
            text: "Why is the sky blue?".into(),
        },
        ParentCommand::StartTalk { device },
    ];
    for command in commands {
        assert_eq!(message(sibling.parent(&f.parent, command).await), refused);
    }
    assert_eq!(
        message(sibling.open_talk(&f.parent, device, "v=0".into()).await),
        refused
    );
    // Nothing may act as the Sibling's agent, even with the device's own credential.
    for command in [DeviceCommand::Poll {}, DeviceCommand::Voices {}] {
        assert_eq!(message(sibling.device(&f.token, command).await), refused);
    }
    // The voices were not touched by the refused commands.
    let voices = f
        .hub
        .device(&f.token, DeviceCommand::Voices {})
        .await
        .unwrap();
    assert_eq!(voices.voices.len(), 2);
}

#[tokio::test]
async fn a_sibling_keeps_its_name_license_and_ai_settings() {
    let f = fixture().await;
    let sibling = f.hub.clone().with_role(Role::Sibling);
    sibling
        .parent(&f.parent, rename(f.device, "Study Sibling"))
        .await
        .unwrap();
    sibling
        .parent(
            &f.parent,
            ParentCommand::ConfigureAiMode {
                device: f.device,
                mode: AiMode::LocalOnly,
            },
        )
        .await
        .unwrap();
    // An empty token removes a license; the command itself works on a Sibling.
    sibling
        .parent(
            &f.parent,
            ParentCommand::InstallLicense {
                device: f.device,
                token: String::new(),
            },
        )
        .await
        .unwrap();
    let snapshot = sibling
        .parent(&f.parent, ParentCommand::List { family: f.family })
        .await
        .unwrap();
    let settings = &snapshot.settings[0];
    assert_eq!(settings.role, Role::Sibling);
    assert_eq!(settings.name, "Study Sibling");
    assert_eq!(settings.ai_mode, AiMode::LocalOnly);
}

#[test]
fn roles_come_from_the_installer_and_unknown_ones_are_refused() {
    assert_eq!(Role::from_setting(None).unwrap(), Role::Buddy);
    assert_eq!(Role::from_setting(Some("")).unwrap(), Role::Buddy);
    assert_eq!(Role::from_setting(Some("buddy")).unwrap(), Role::Buddy);
    assert_eq!(
        Role::from_setting(Some(" sibling\n")).unwrap(),
        Role::Sibling
    );
    for value in ["Sibling", "helper", "buddy,sibling"] {
        assert!(Role::from_setting(Some(value)).is_err(), "{value}");
    }
    assert_eq!((Role::Buddy.code(), Role::Sibling.code()), (1, 2));
    assert!(buddy::same_name(" Atlas", "atlas "));
    assert!(!buddy::same_name("Atlas", "Atlas Jr"));
}
