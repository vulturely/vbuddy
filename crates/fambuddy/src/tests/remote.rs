//! Exercise real MLS and SQLCipher around the unchanged approval workflow.
use super::{approve, fixture, submit};
use crate::{
    application::{Hub, RemoteSetup},
    protocol::{DeviceCommand, ParentCommand},
    relay::{self, Binding, Peer},
    storage::Store,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use uuid::Uuid;
use vulture_chat_crypto::execute_state;

fn encrypt(account: &str, state: &mut String, binding: &Binding, payload: Value) -> Vec<u8> {
    let now = chrono::Utc::now().timestamp_millis();
    let clear = json!({"version":1,"binding":binding,"id":Uuid::new_v4(),"expires_at":now+30_000,"payload":payload});
    let transition = execute_state(account, json!({"action":"encrypt","roomId":binding.channel,"generation":1,"plaintext":clear.to_string()}), Some(state), (now/1000) as u64).unwrap();
    *state = transition.state.unwrap();
    STANDARD
        .decode(transition.output["ciphertext"].as_str().unwrap())
        .unwrap()
}
/// One encrypted request from the paired parent over the bound channel.
struct Remote<'a> {
    token: &'a str,
    account: &'a str,
    state: &'a mut String,
    binding: &'a Binding,
}
async fn remote(
    hub: &Hub,
    channel: Remote<'_>,
    command: ParentCommand,
) -> Result<crate::protocol::Output, crate::domain::Error> {
    let request = encrypt(
        channel.account,
        channel.state,
        channel.binding,
        json!({"token":channel.token,"command":command}),
    );
    let (parent, envelope) = hub
        .open_remote(channel.binding.channel, &request)
        .await
        .unwrap();
    relay::dispatch::execute(
        hub,
        parent,
        channel.binding,
        serde_json::from_value(envelope.payload).unwrap(),
    )
    .await
    .map(|(output, _)| output)
}
#[tokio::test]
async fn remote_commands_preserve_exact_approval_gates_and_durable_replay_protection() {
    let mut f = fixture().await;
    f.hub = f.hub.with_relay("https://vulture.example".into()).unwrap();
    let now = chrono::Utc::now().timestamp() as u64;
    let account = "paired-parent";
    let identity = execute_state(account, json!({"action":"identity"}), None, now).unwrap();
    let peer = Peer {
        account_id: account.into(),
        device_id: identity.output["deviceId"].as_str().unwrap().into(),
        fingerprint: identity.output["fingerprint"].as_str().unwrap().into(),
        key_package: identity.output["keyPackages"][0].as_str().unwrap().into(),
    };
    let channel = Uuid::new_v4();
    let enrollment = f
        .hub
        .enable_remote(
            &f.parent,
            RemoteSetup {
                device: f.device,
                channel,
                origin: "https://vulture.example".into(),
                credential: format!("vfr_{}", "a".repeat(64)),
                peer: peer.clone(),
            },
        )
        .await
        .unwrap();
    let binding = enrollment.session.binding;
    let joined = execute_state(account, json!({"action":"join","roomId":channel,"generation":1,"roster":[enrollment.session.own,peer],"welcome":enrollment.welcome}), identity.state.as_deref(), now).unwrap();
    let mut state = joined.state.unwrap();
    let turn = submit(&f).await;
    let before = super::review(&f).await;
    let forbidden_provider = encrypt(
        account,
        &mut state,
        &binding,
        json!({
            "token":f.parent,
            "command":ParentCommand::SaveProvider { device:f.device, config:crate::domain::AiConfig {
                provider:"openai".into(), model:"unapproved household change".into(),
                endpoint:String::new(), api_key:"test-only".into(), max_microusd_per_token:1, ..Default::default()
            }}
        }),
    );
    let (parent, envelope) = f
        .hub
        .open_remote(channel, &forbidden_provider)
        .await
        .unwrap();
    assert!(relay::dispatch::execute(
        &f.hub,
        parent,
        &binding,
        serde_json::from_value(envelope.payload).unwrap()
    )
    .await
    .is_err());
    let after = super::review(&f).await;
    assert_eq!(before.review, after.review);
    assert_eq!(before.destination, after.destination);
    assert_eq!(before.stage, after.stage);
    let review = after.review.unwrap();
    let request = json!({"token":f.parent,"command":ParentCommand::Approve { device:f.device,turn,review },"watch":false});
    let ciphertext = encrypt(account, &mut state, &binding, request);
    let (parent, envelope) = f.hub.open_remote(channel, &ciphertext).await.unwrap();
    let request = serde_json::from_value(envelope.payload).unwrap();
    relay::dispatch::execute(&f.hub, parent, &binding, request)
        .await
        .unwrap();
    assert_eq!(f.provider.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
        .playback
        .is_none());
    let reopened = Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let restarted = Hub::new(reopened, f.provider.clone())
        .with_license_authority(crate::domain::license::testing::authority())
        .with_relay("https://vulture.example".into())
        .unwrap();
    assert!(restarted.open_remote(channel, &ciphertext).await.is_err());
    let forbidden = encrypt(
        account,
        &mut state,
        &binding,
        json!({"token":f.parent,"command":ParentCommand::Announce { device:Uuid::new_v4(),text:"wrong device".into() }}),
    );
    let (parent, envelope) = f.hub.open_remote(channel, &forbidden).await.unwrap();
    assert!(relay::dispatch::execute(
        &f.hub,
        parent,
        &binding,
        serde_json::from_value(envelope.payload).unwrap()
    )
    .await
    .is_err());
    let review = super::review(&f).await.review.unwrap();
    let answer = encrypt(
        account,
        &mut state,
        &binding,
        json!({"token":f.parent,"command":ParentCommand::Approve { device:f.device,turn,review }}),
    );
    let (parent, envelope) = f.hub.open_remote(channel, &answer).await.unwrap();
    relay::dispatch::execute(
        &f.hub,
        parent,
        &binding,
        serde_json::from_value(envelope.payload).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        f.hub
            .device(&f.token, DeviceCommand::Poll {})
            .await
            .unwrap()
            .playback
            .unwrap()
            .text,
        "Sunlight scatters in the air."
    );
    // Remote parents see the bound device's live caption, may switch it off, and may only
    // ask the bound device.
    let listed = remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::List { family: f.family },
    )
    .await
    .unwrap();
    assert_eq!(listed.captions[0].turn, turn);
    assert!(remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::Ask {
            device: Uuid::new_v4(),
            text: "Why is the sky blue?".into(),
        }
    )
    .await
    .is_err());
    let hidden = remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::ConfigureCaptions {
            device: f.device,
            enabled: false,
        },
    )
    .await
    .unwrap();
    assert!(!hidden.settings[0].captions_enabled);
    assert!(hidden.captions.is_empty());
    let pinned = remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::ConfigureScreenPin {
            device: f.device,
            pin: "2580".into(),
        },
    )
    .await
    .unwrap();
    assert!(pinned.settings[0].screen_pin_set);
    let automatic = remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::ConfigureUpdates {
            device: f.device,
            automatic: true,
        },
    )
    .await
    .unwrap();
    assert!(automatic.settings[0].updates.automatic);
    // Update now is scoped to the bound device like every other device command.
    assert!(remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::InstallUpdate {
            device: Uuid::new_v4(),
        },
    )
    .await
    .is_err());
    // Voice labels and revisions are scoped to the bound device as well.
    let labelled = remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::LabelVoice {
            device: f.device,
            speaker: f.child,
            name: "Maya".into(),
            role: crate::domain::asker::AskerRole::Child,
        },
    )
    .await
    .unwrap();
    assert_eq!(labelled.voice_labels.len(), 2);
    assert!(labelled
        .voice_labels
        .iter()
        .all(|label| label.device == binding.device));
    for command in [
        ParentCommand::LabelVoice {
            device: Uuid::new_v4(),
            speaker: f.speaker,
            name: "Maya".into(),
            role: crate::domain::asker::AskerRole::Child,
        },
        ParentCommand::Revise {
            device: Uuid::new_v4(),
            turn,
            instruction: "Shorter.".into(),
        },
    ] {
        assert!(remote(
            &f.hub,
            Remote {
                token: &f.parent,
                account,
                state: &mut state,
                binding: &binding,
            },
            command,
        )
        .await
        .is_err());
    }
    // A license can be renewed from away for the bound device only; never echoed back.
    let renewal = crate::domain::license::testing::token(&[
        crate::domain::license::REMOTE_ACCESS,
        crate::domain::license::LIVE_CAMERA,
    ]);
    let renewed = remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::InstallLicense {
            device: f.device,
            token: renewal.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        renewed.settings[0].license.features,
        [
            crate::domain::license::REMOTE_ACCESS,
            crate::domain::license::LIVE_CAMERA
        ]
    );
    assert!(!serde_json::to_string(&renewed).unwrap().contains(&renewal));
    assert!(remote(
        &f.hub,
        Remote {
            token: &f.parent,
            account,
            state: &mut state,
            binding: &binding,
        },
        ParentCommand::InstallLicense {
            device: Uuid::new_v4(),
            token: renewal,
        },
    )
    .await
    .is_err());
    f.hub.disable_remote(&f.parent, channel).await.unwrap();
    assert!(f.hub.open_remote(channel, &answer).await.is_err());
    assert!(f
        .hub
        .seal_remote(channel, json!({"private":"answer"}))
        .await
        .is_err());
    // Disabling remote transport does not disable ordinary local approval workflows.
    f.hub
        .device(&f.token, DeviceCommand::Complete { turn })
        .await
        .unwrap();
    let local = submit(&f).await;
    approve(&f, local).await;
    assert_eq!(f.provider.0.load(std::sync::atomic::Ordering::SeqCst), 2);
}
