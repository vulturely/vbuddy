use super::*;
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_real_peers_exchange_native_opus_and_revoke_without_cloud_or_python() {
    exchange(vec![], false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires FAMBUDDY_TEST_TURN_FILE with private short-lived platform TURN credentials"]
async fn platform_turn_relay_only_native_audio_and_video() {
    let path = std::env::var_os("FAMBUDDY_TEST_TURN_FILE")
        .expect("Provide private short-lived platform TURN credentials");
    let bytes = std::fs::read(path).expect("Read private TURN fixture");
    assert!(bytes.len() <= 65536);
    let value: serde_json::Value = serde_json::from_slice(&bytes).expect("Invalid TURN fixture");
    let urls = if let Some(url) = value["urls"].as_str() {
        vec![url.to_owned()]
    } else {
        value["urls"]
            .as_array()
            .expect("TURN URLs required")
            .iter()
            .map(|v| v.as_str().expect("TURN URL must be string").to_owned())
            .collect()
    };
    let relay = wire::MediaIceServer {
        urls,
        username: value["username"]
            .as_str()
            .expect("TURN username required")
            .into(),
        credential: value["credential"]
            .as_str()
            .expect("TURN credential required")
            .into(),
    };
    exchange(vec![relay], true).await;
}
async fn exchange(servers: Vec<wire::MediaIceServer>, relay_only: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut engine = MediaEngine::default();
    engine.register_default_codecs().unwrap();
    let parent = Arc::new(
            APIBuilder::new()
                .with_media_engine(engine)
                .build()
                .new_peer_connection(RTCConfiguration{ice_servers:ice_servers(&servers,&servers.iter().flat_map(|s|s.urls.clone()).collect::<Vec<_>>()).unwrap(),ice_transport_policy:if relay_only{webrtc::peer_connection::policy::ice_transport_policy::RTCIceTransportPolicy::Relay}else{webrtc::peer_connection::policy::ice_transport_policy::RTCIceTransportPolicy::All},..Default::default()})
                .await
                .unwrap(),
        );
    let outgoing = Arc::new(TrackLocalStaticSample::new(
        RTCRtpCodecCapability {
            mime_type: "audio/opus".into(),
            clock_rate: 48000,
            channels: 2,
            ..Default::default()
        },
        "parent".into(),
        "parent".into(),
    ));
    parent
        .add_track(outgoing.clone() as Arc<dyn TrackLocal + Send + Sync>)
        .await
        .unwrap();
    parent
        .add_track(Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: "video/VP8".into(),
                clock_rate: 90000,
                ..Default::default()
            },
            "parent-camera".into(),
            "parent".into(),
        )) as Arc<dyn TrackLocal + Send + Sync>)
        .await
        .unwrap();
    let (heard_tx, mut heard) = mpsc::channel(32);
    let (video_tx, mut seen) = mpsc::channel(8);
    parent.on_track(Box::new(move |track, _, _| {
        let tx = heard_tx.clone();
        let video = video_tx.clone();
        Box::pin(async move {
            tokio::spawn(async move {
                if track.kind() == RTPCodecType::Video {
                    while let Ok((packet, _)) = track.read_rtp().await {
                        let _ = video.try_send(packet.payload.to_vec());
                    }
                    return;
                }
                let mut decoder = Opus::open(false).unwrap();
                while let Ok((packet, _)) = track.read_rtp().await {
                    if let Ok(pcm) = decoder.decode(&packet.payload) {
                        let _ = tx.try_send(pcm);
                    }
                }
            });
        })
    }));
    let answer_parent = Arc::clone(&parent);
    let signaling: Signaling = Arc::new(move |answer| {
        let parent = Arc::clone(&answer_parent);
        Box::pin(async move {
            parent
                .set_remote_description(RTCSessionDescription::answer(answer.sdp)?)
                .await?;
            Ok(())
        })
    });
    let granted = Arc::new(AtomicBool::new(true));
    let authority_granted = Arc::clone(&granted);
    let authority: Authority = Arc::new(move |session, _video| {
        session == "trusted" && authority_granted.load(Ordering::Acquire)
    });
    let (play_tx, mut played) = mpsc::channel(32);
    let mut device = MediaSession::with_signaling(
        signaling,
        authority,
        servers.iter().flat_map(|s| s.urls.clone()).collect(),
        Arc::new(move |_, pcm| {
            let _ = play_tx.try_send(pcm);
        }),
    );
    device.relay_only = relay_only;
    let offer = parent.create_offer(None).await.unwrap();
    let mut gathered = parent.gathering_complete_promise().await;
    parent.set_local_description(offer).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), gathered.recv())
        .await
        .unwrap();
    device
        .update(Some(wire::TalkDescription {
            session: "trusted".into(),
            sdp: parent.local_description().await.unwrap().sdp,
            video: true,
            ice_servers: servers,
        }))
        .await
        .unwrap();
    let pcm: Vec<_> = (0..320)
        .flat_map(|i| {
            (((i as f64 / 16000.0 * 440.0 * std::f64::consts::TAU).sin() * 12000.0) as i16)
                .to_le_bytes()
        })
        .collect();
    let mut encoder = Opus::open(true).unwrap();
    let jpeg = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=16x16",
            "-frames:v",
            "1",
            "-threads",
            "1",
            "-c:v",
            "mjpeg",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(jpeg.status.success());
    super::super::camera::validate_jpeg(&jpeg.stdout).unwrap();
    let exchange = async {
        loop {
            device.send(pcm.clone()).unwrap();
            device.send_video(jpeg.stdout.clone()).unwrap();
            let encoded = encoder.encode(&pcm).unwrap();
            outgoing
                .write_sample(&Sample {
                    data: encoded.into(),
                    duration: Duration::from_millis(20),
                    ..Default::default()
                })
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            if !heard.is_empty() && !played.is_empty() && !seen.is_empty() {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), exchange)
        .await
        .expect("Real SRTP/ICE peers must deliver native Opus both ways and encoded VP8 video");
    assert_eq!(heard.recv().await.unwrap().len(), 640);
    assert_eq!(played.recv().await.unwrap().len(), 640);
    assert!(!seen.recv().await.unwrap().is_empty());
    granted.store(false, Ordering::Release);
    device.close().await;
    assert!(device.peer.is_none());
    assert!(device.tasks.is_empty());
    assert!(device.audio.is_none());
    parent.close().await.unwrap();
}
#[test]
fn native_opus_encodes_and_decodes_audio_instead_of_sending_pcm_as_rtp() {
    let mut encoder = Opus::open(true).expect("Install native libopus");
    let mut decoder = Opus::open(false).unwrap();
    let pcm: Vec<_> = (0..320)
        .flat_map(|i| {
            (((i as f64 / 16000.0 * 440.0 * std::f64::consts::TAU).sin() * 12000.0) as i16)
                .to_le_bytes()
        })
        .collect();
    let packet = encoder.encode(&pcm).unwrap();
    assert!(!packet.is_empty());
    assert!(packet.len() < pcm.len());
    let decoded = decoder.decode(&packet).unwrap();
    assert_eq!(decoded.len(), 640);
    assert!(decoded
        .as_chunks::<2>()
        .0
        .iter()
        .any(|b| i16::from_le_bytes([b[0], b[1]]) != 0));
    assert!(decoder.decode(&[]).is_err());
    assert!(decoder.decode(&vec![0; 4097]).is_err());
}
#[test]
fn relay_pins_and_bounded_credentials() {
    let allowed = vec!["turn:relay.example:3478".into()];
    let relay = wire::MediaIceServer {
        urls: allowed.clone(),
        username: "user".into(),
        credential: "secret".into(),
    };
    assert_eq!(
        ice_servers(std::slice::from_ref(&relay), &allowed)
            .unwrap()
            .len(),
        1
    );
    assert!(ice_servers(&[relay.clone(), relay.clone()], &allowed).is_err());
    for case in 0..6 {
        let mut relay = relay.clone();
        match case {
            0 => relay.urls.clear(),
            1 => relay.urls = vec!["stun:relay.example".into()],
            2 => relay.urls.push(relay.urls[0].clone()),
            3 => relay.username = "bad user".into(),
            4 => relay.credential.clear(),
            _ => relay.urls = vec!["turn:unapproved".into()],
        }
        assert!(ice_servers(&[relay], &allowed).is_err());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn authenticated_same_session_offer_reopens_after_auth_loss_closed_peer() {
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    };
    async fn offer(count: Arc<AtomicUsize>) -> (Arc<RTCPeerConnection>, wire::TalkDescription) {
        let mut engine = MediaEngine::default();
        engine.register_default_codecs().unwrap();
        let peer = Arc::new(
            APIBuilder::new()
                .with_media_engine(engine)
                .build()
                .new_peer_connection(RTCConfiguration::default())
                .await
                .unwrap(),
        );
        peer.add_track(Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: "audio/opus".into(),
                clock_rate: 48000,
                channels: 2,
                ..Default::default()
            },
            "parent".into(),
            "parent".into(),
        )) as Arc<dyn TrackLocal + Send + Sync>)
            .await
            .unwrap();
        peer.on_track(Box::new(move |track, _, _| {
            let count = Arc::clone(&count);
            Box::pin(async move {
                tokio::spawn(async move {
                    if track.read_rtp().await.is_ok() {
                        count.fetch_add(1, Ordering::AcqRel);
                    }
                });
            })
        }));
        let description = peer.create_offer(None).await.unwrap();
        let mut gathered = peer.gathering_complete_promise().await;
        peer.set_local_description(description).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), gathered.recv())
            .await
            .unwrap();
        let sdp = peer.local_description().await.unwrap().sdp;
        (
            peer,
            wire::TalkDescription {
                session: "same-session".into(),
                sdp,
                video: false,
                ice_servers: vec![],
            },
        )
    }
    let count = Arc::new(AtomicUsize::new(0));
    let (parent, first) = offer(Arc::clone(&count)).await;
    let answer_peer = Arc::new(Mutex::new(Arc::clone(&parent)));
    let signaling_peer = Arc::clone(&answer_peer);
    let signaling: Signaling = Arc::new(move |answer| {
        let peer = Arc::clone(&signaling_peer.lock().unwrap());
        Box::pin(async move {
            peer.set_remote_description(RTCSessionDescription::answer(answer.sdp)?)
                .await?;
            Ok(())
        })
    });
    let granted = Arc::new(AtomicBool::new(true));
    let authority_granted = Arc::clone(&granted);
    let authority: Authority = Arc::new(move |_, _| authority_granted.load(Ordering::Acquire));
    let mut device =
        MediaSession::with_signaling(signaling, authority, vec![], Arc::new(|_, _| {}));
    device.update(Some(first.clone())).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while count.load(Ordering::Acquire) < 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    granted.store(false, Ordering::Release);
    // Await the authority watchdog and asynchronous peer teardown explicitly.
    tokio::time::timeout(Duration::from_secs(2), async {
        while device.peer.as_ref().unwrap().connection_state()
            != webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Closed
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Revoked peer did not close");
    assert!(device.update(Some(first)).await.is_err());
    assert!(device.peer.is_none());
    let (renewed, offer) = offer(Arc::clone(&count)).await;
    *answer_peer.lock().unwrap() = Arc::clone(&renewed);
    granted.store(true, Ordering::Release);
    device.update(Some(offer)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while count.load(Ordering::Acquire) < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    device.close().await;
    parent.close().await.unwrap();
    renewed.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_offers_frames_and_native_decoder_errors_never_leave_partial_media_workers() {
    let signaling: Signaling = Arc::new(|_| Box::pin(async { Err("Signaling denied".into()) }));
    let mut media = MediaSession::with_signaling(
        signaling,
        Arc::new(|_, _| true),
        vec![],
        Arc::new(|_, _| {}),
    );
    for session in [String::new(), "x".repeat(129), "valid".into()] {
        assert!(media
            .update(Some(wire::TalkDescription {
                session,
                sdp: "invalid SDP".into(),
                video: false,
                ice_servers: vec![]
            }))
            .await
            .is_err());
        assert!(media.peer.is_none());
        assert!(media.tasks.is_empty());
    }
    for pcm in [vec![], vec![0], vec![0; 4098]] {
        assert!(media.send(pcm).is_err());
    }
    assert!(media.send_video(vec![0]).is_err());
    let mut decoder = Opus::open(false).unwrap();
    assert!(decoder.decode(&[0xff]).is_err());
}
#[test]
fn media_relay_count_url_and_credential_byte_limits_are_enforced() {
    let allowed = vec!["turn:relay.example".to_owned()];
    let base = wire::MediaIceServer {
        urls: allowed.clone(),
        username: "user".into(),
        credential: "secret".into(),
    };
    for case in 0..7 {
        let mut relay = base.clone();
        match case {
            0 => relay.urls = vec![allowed[0].clone(); 5],
            1 => relay.username.clear(),
            2 => relay.username = "u".repeat(257),
            3 => relay.credential = "c".repeat(1025),
            4 => relay.credential = "\u{7f}".into(),
            5 => relay.urls = vec![format!("turn:{}", "a".repeat(512))],
            _ => relay.username = "\u{1f}".into(),
        }
        assert!(ice_servers(&[relay], &allowed).is_err());
    }
}
