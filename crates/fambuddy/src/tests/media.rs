//! Media authority is explicit, scoped and revocable without opening hardware.
use super::{fixture, Fixture};
use crate::{
    application::media::{IceServer, MediaOptions},
    protocol::{DeviceCommand, ParentCommand},
    storage::Store,
};
use uuid::Uuid;

const AUDIO: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
const VIDEO: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n";
const TURN: &str = "turns:relay.example:5349?transport=tcp";

fn video() -> MediaOptions {
    MediaOptions {
        video: true,
        ..Default::default()
    }
}
async fn camera(f: &Fixture, enabled: bool) {
    f.hub
        .parent(
            &f.parent,
            ParentCommand::ConfigureCamera {
                device: f.device,
                enabled,
            },
        )
        .await
        .unwrap();
}
async fn poll(f: &Fixture) -> crate::protocol::Output {
    f.hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .unwrap()
}

#[tokio::test]
async fn camera_is_off_by_default_and_enabling_never_starts_capture() {
    let f = fixture().await;
    let initial = poll(&f).await;
    assert!(!initial.settings[0].camera_enabled);
    assert!(initial.talk.is_none());
    assert!(initial.talk_offer.is_none());
    assert!(f
        .hub
        .open_media(&f.parent, f.device, VIDEO.into(), MediaOptions::default())
        .await
        .is_err());
    assert!(f
        .hub
        .open_media(&f.parent, f.device, VIDEO.into(), video())
        .await
        .is_err());
    assert!(f
        .hub
        .parent(
            &f.token,
            ParentCommand::ConfigureCamera {
                device: f.device,
                enabled: true
            }
        )
        .await
        .is_err());
    assert!(f
        .hub
        .parent(
            &f.parent,
            ParentCommand::ConfigureCamera {
                device: Uuid::new_v4(),
                enabled: true
            }
        )
        .await
        .is_err());
    camera(&f, true).await;
    let enabled = poll(&f).await;
    assert!(enabled.settings[0].camera_enabled);
    assert!(enabled.talk.is_none());
    assert!(enabled.talk_offer.is_none());
    let session = f
        .hub
        .open_media(&f.parent, f.device, VIDEO.into(), video())
        .await
        .unwrap();
    let active = poll(&f).await;
    assert_eq!(active.talk, Some(session));
    assert!(active.talk_offer.unwrap().video);
    camera(&f, false).await;
    let stopped = poll(&f).await;
    assert!(!stopped.settings[0].camera_enabled);
    assert!(stopped.talk.is_none());
    assert!(stopped.talk_offer.is_none());
    assert!(f
        .hub
        .peek_media_answer(&f.parent, f.device, session)
        .await
        .is_err());
    camera(&f, true).await;
    assert!(poll(&f).await.talk.is_none());
}

#[tokio::test]
async fn mute_and_revoke_end_media_leases() {
    let f = fixture().await;
    camera(&f, true).await;
    let video_session = f
        .hub
        .open_media(&f.parent, f.device, VIDEO.into(), video())
        .await
        .unwrap();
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
    assert!(poll(&f).await.talk.is_none());
    assert!(f
        .hub
        .peek_media_answer(&f.parent, f.device, video_session)
        .await
        .is_err());
    assert!(f
        .hub
        .open_media(&f.parent, f.device, AUDIO.into(), MediaOptions::default())
        .await
        .is_err());
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Configure {
                device: f.device,
                wake_word: "hey buddy".into(),
                muted: false,
            },
        )
        .await
        .unwrap();
    let audio_session = f
        .hub
        .open_media(&f.parent, f.device, AUDIO.into(), MediaOptions::default())
        .await
        .unwrap();
    assert_eq!(poll(&f).await.talk, Some(audio_session));
    f.hub
        .parent(&f.parent, ParentCommand::Revoke { device: f.device })
        .await
        .unwrap();
    assert!(f
        .hub
        .device(&f.token, DeviceCommand::Poll {})
        .await
        .is_err());
    assert!(f
        .hub
        .peek_media_answer(&f.parent, f.device, audio_session)
        .await
        .is_err());
}

#[tokio::test]
async fn media_answer_and_close_require_the_parent_who_opened_the_lease() {
    let f = fixture().await;
    let mut store = Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let code = store.phone_code().unwrap();
    let other = store.pair_phone(&code).unwrap().token;
    assert!(f
        .hub
        .open_media(&f.token, f.device, AUDIO.into(), MediaOptions::default())
        .await
        .is_err());
    assert!(f
        .hub
        .open_media(
            &f.parent,
            Uuid::new_v4(),
            AUDIO.into(),
            MediaOptions::default()
        )
        .await
        .is_err());
    let session = f
        .hub
        .open_media(&f.parent, f.device, AUDIO.into(), MediaOptions::default())
        .await
        .unwrap();
    f.hub
        .device(
            &f.token,
            DeviceCommand::TalkAnswer {
                session,
                sdp: AUDIO.into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        f.hub
            .peek_media_answer(&f.parent, f.device, session)
            .await
            .unwrap()
            .as_deref(),
        Some(AUDIO)
    );
    assert!(f
        .hub
        .peek_media_answer(&other, f.device, session)
        .await
        .is_err());
    assert!(f.hub.talk_answer(&other, f.device, session).await.is_err());
    f.hub.close_talk(&other, f.device, session).await;
    assert_eq!(
        f.hub
            .peek_media_answer(&f.parent, f.device, session)
            .await
            .unwrap()
            .as_deref(),
        Some(AUDIO)
    );
    f.hub.close_talk(&f.parent, f.device, session).await;
    assert!(poll(&f).await.talk.is_none());
    assert!(f
        .hub
        .peek_media_answer(&f.parent, f.device, session)
        .await
        .is_err());
}

#[tokio::test]
async fn turn_destinations_must_exactly_match_the_device_allowlist() {
    let mut f = fixture().await;
    f.hub = f.hub.with_media_urls(vec![TURN.into()]);
    let options = |url: &str| MediaOptions {
        video: false,
        ice_servers: vec![IceServer {
            urls: vec![url.into()],
            username: "fixture-user".into(),
            credential: "fixture-turn-credential".into(),
        }],
    };
    for url in [
        "turns:unapproved.example:5349?transport=tcp",
        "turns:relay.example:5349?transport=udp",
        "turn:relay.example:5349?transport=tcp",
    ] {
        assert!(f
            .hub
            .open_media(&f.parent, f.device, AUDIO.into(), options(url))
            .await
            .is_err());
    }
    assert!(poll(&f).await.talk.is_none());
    let session = f
        .hub
        .open_media(&f.parent, f.device, AUDIO.into(), options(TURN))
        .await
        .unwrap();
    let offer = poll(&f).await.talk_offer.unwrap();
    assert_eq!(offer.session, session);
    assert_eq!(offer.ice_servers.len(), 1);
    assert_eq!(offer.ice_servers[0].urls, vec![TURN]);
    assert!(!offer.video);
    f.hub.close_talk(&f.parent, f.device, session).await;
}
