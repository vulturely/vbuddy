use super::*;
use crate::application::ports::runtime::gateway::{GatewayPort, Reply};
#[derive(Clone, Default)]
struct Gateway {
    commands: Arc<Mutex<Vec<Command>>>,
    fail: bool,
    /// How the hub answers a screen PIN check.
    pin: Option<tonic::Code>,
    answer: Option<Arc<webrtc::peer_connection::RTCPeerConnection>>,
    /// What the hub answers a mint with: a refusal code, or a code and fingerprint.
    minted: Arc<Mutex<Vec<wire::MintSetupCodeRequest>>>,
    mint_refusal: Option<tonic::Code>,
    fingerprint: Option<String>,
}
impl GatewayPort for Gateway {
    fn mint_setup_code(
        &self,
        request: wire::MintSetupCodeRequest,
    ) -> Reply<wire::MintSetupCodeResponse> {
        let relay = request.scope == wire::SetupScope::Relay as i32;
        self.minted.lock().unwrap().push(request);
        let refusal = self.mint_refusal;
        let fingerprint = self.fingerprint.clone().unwrap_or_default();
        Box::pin(async move {
            if let Some(code) = refusal {
                return Err(crate::adapters::linux::gateway::coded(tonic::Status::new(
                    code, "refused",
                )));
            }
            Ok(wire::MintSetupCodeResponse {
                code: if relay {
                    format!("vfb1.{}", "QWxpY2U".repeat(10))
                } else {
                    format!("vfp_{}", "a1b2c3d4".repeat(8))
                },
                expires_at_ms: 1_700_000_000_000,
                fingerprint,
            })
        })
    }
    fn command(&self, command: Command) -> Reply<wire::GatewayOutput> {
        let description = match &command {
            Command::TalkAnswer(value) => Some(value.sdp.clone()),
            _ => None,
        };
        let answer = self.answer.clone();
        let refused = match (&command, self.pin) {
            (Command::VerifyScreenPin(_), Some(code)) => Some(code),
            _ => None,
        };
        self.commands.lock().unwrap().push(command);
        if let Some(code) = refused {
            return Box::pin(async move {
                Err(crate::adapters::linux::gateway::refusal(
                    tonic::Status::new(code, "no"),
                ))
            });
        }
        let fail = self.fail;
        Box::pin(async move {
            if let (Some(parent), Some(sdp)) = (answer, description) {
                parent.set_remote_description(webrtc::peer_connection::sdp::session_description::RTCSessionDescription::answer(sdp)?).await?;
            }
            if fail {
                Err("Lost authenticated ACK".into())
            } else {
                Ok(wire::GatewayOutput::default())
            }
        })
    }
    fn speak(
        &self,
        _: wire::SpeakDeviceRequest,
    ) -> Reply<tonic::codegen::BoxStream<wire::SpeakDeviceResponse>> {
        Box::pin(async { Err("No family voice in tests".into()) })
    }
    fn watch(&self) -> Reply<tonic::codegen::BoxStream<wire::WatchDeviceResponse>> {
        Box::pin(async {
            Ok(Box::pin(tonic::codegen::tokio_stream::empty()) as tonic::codegen::BoxStream<_>)
        })
    }
}
fn state() -> wire::GatewayOutput {
    wire::GatewayOutput {
        settings: vec![wire::DeviceSettings {
            device: uuid::Uuid::new_v4().to_string(),
            wake_word: "hey buddy".into(),
            muted: false,
            camera_enabled: false,
            captions_enabled: true,
            screen_pin_set: false,
            ..Default::default()
        }],
        voices: vec![wire::Speaker {
            id: "enrolled".into(),
            samples: vec![],
        }],
        ..Default::default()
    }
}
fn config(dir: &std::path::Path) -> Configuration {
    Configuration {
        socket: dir.join("capture.sock"),
        voice_feedback: false,
        display_enabled: true,
        display_uid: Some(10),
        capture_uid: 11,
        indicator_file: Some(dir.join("state")),
        ..Configuration::default()
    }
}
async fn call(agent: Arc<Agent>, value: Value) -> crate::Result<Value> {
    tokio::task::spawn_blocking(move || agent.capture(value))
        .await
        .unwrap()
}
async fn settled(agent: &Arc<Agent>) {
    for _ in 0..100 {
        if !agent.bridge.lock().unwrap().speaking {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("Speech worker must settle");
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn consumed_approved_claim_completes_once_after_expiry_and_lost_ack_is_not_retried() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let gateway = Gateway {
            fail,
            ..Default::default()
        };
        let commands = Arc::clone(&gateway.commands);
        let agent = Agent::new(config(dir.path()), gateway);
        let mut output = state();
        let turn = uuid::Uuid::new_v4().to_string();
        output.authorized_playback = Some(turn.clone());
        output.playback = Some(wire::Playback {
            turn: turn.clone(),
            text: "private approved answer".into(),
            expires_at: "2000-01-01T00:00:00Z".into(),
        });
        agent.receive(output).unwrap();
        settled(&agent).await;
        let commands = commands.lock().unwrap();
        assert_eq!(commands.len(), 1);
        assert!(matches!(&commands[0],Command::Complete(target)if target.turn==turn));
        assert!(agent.display_snapshot().messages.is_empty());
        assert_eq!(agent.bridge.lock().unwrap().fresh(Instant::now()), !fail);
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pending_approval_preempts_notice_but_waits_for_cleanup_and_never_drops_claim() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let agent = Agent::new(config(dir.path()), gateway);
    agent.receive(state()).unwrap();
    agent.bridge.lock().unwrap().speaking = true;
    let mut output = state();
    output.authorized_playback = Some("claim".into());
    output.playback = Some(wire::Playback {
        turn: "claim".into(),
        text: "approved".into(),
        expires_at: "2000-01-01T00:00:00Z".into(),
    });
    agent.receive(output.clone()).unwrap();
    assert!(commands.lock().unwrap().is_empty());
    assert!(agent.receive(output).is_err());
    let worker = Arc::clone(&agent);
    assert!(
        !tokio::task::spawn_blocking(move || worker.notice(Notice::Listening))
            .await
            .unwrap()
    );
    settled(&agent).await;
    assert_eq!(commands.lock().unwrap().len(), 1);
    assert!(agent.pending.lock().unwrap().is_empty());
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capture_requests_reject_arbitrary_options_unknown_speakers_and_live_session_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::new(config(dir.path()), Gateway::default());
    agent.receive(state()).unwrap();
    for value in [
        json!([]),
        json!({}),
        json!({"action":"unknown"}),
        json!({"action":"settings","unexpected":true}),
        json!({"action":"submit","speaker":"unknown","turn":"x","session":"x","text":"secret"}),
        json!({"action":"submit","speaker":"enrolled","turn":"x","session":"x","text":""}),
        json!({"action":"wake","speaker":null}),
    ] {
        assert!(call(Arc::clone(&agent), value).await.is_err());
    }
    let mut output = state();
    output.talk = Some("live".into());
    agent.receive(output).unwrap();
    for value in [
        json!({"action":"talk","session":"other","pcm":"AAA="}),
        json!({"action":"talk","session":"live","pcm":"AA=="}),
        json!({"action":"video","session":"live","jpeg":"AAA="}),
        json!({"action":"submit","speaker":"enrolled","turn":"x","session":"x","text":"question"}),
    ] {
        assert!(call(Arc::clone(&agent), value).await.is_err());
    }
    agent.fail_closed();
    assert!(call(
        Arc::clone(&agent),
        json!({"action":"submit","speaker":"enrolled","turn":"x","session":"x","text":"question"})
    )
    .await
    .is_err());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("state")).unwrap(),
        "offline-muted\n"
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submit_lost_ack_clears_private_display_and_status_before_returning_error() {
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::new(
        config(dir.path()),
        Gateway {
            fail: true,
            ..Default::default()
        },
    );
    agent.receive(state()).unwrap();
    agent
        .display
        .lock()
        .unwrap()
        .accepted("private previous message", Instant::now());
    assert!(call(
        Arc::clone(&agent),
        json!({"action":"submit","speaker":"enrolled","turn":"x","session":"x","text":"question"})
    )
    .await
    .is_err());
    assert!(!agent.bridge.lock().unwrap().fresh(Instant::now()));
    assert!(agent.display_snapshot().messages.is_empty());
}

struct Speech {
    fail: bool,
    started: Arc<Mutex<Vec<String>>>,
}
impl crate::application::ports::runtime::SpeechOutput for Speech {
    fn speak(
        &self,
        _: &Configuration,
        spoken: crate::application::ports::voice::Spoken<'_>,
        _: Instant,
        authorized: &dyn Fn() -> bool,
        started: &dyn Fn(),
    ) -> crate::Result<bool> {
        let text = spoken.text();
        if self.fail {
            return Err("Native speaker unavailable".into());
        }
        if !authorized() {
            return Ok(false);
        }
        started();
        self.started.lock().unwrap().push(text.into());
        Ok(authorized())
    }
}
fn with_speech(config: Configuration, gateway: Gateway, speech: Speech) -> Arc<Agent> {
    let mut agent = Agent::new(config, gateway);
    Arc::get_mut(&mut agent).unwrap().speech = Arc::new(speech);
    agent
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fixed_pair_and_listening_cues_publish_only_during_authorized_speech_and_errors_fail_closed(
) {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config(dir.path());
        config.voice_feedback = true;
        let started = Arc::new(Mutex::new(vec![]));
        let agent = with_speech(
            config,
            Gateway::default(),
            Speech {
                fail,
                started: Arc::clone(&started),
            },
        );
        let mut paired = crate::adapters::linux::gateway::snapshot(state());
        paired.settings[0].muted = true;
        assert_eq!(
            agent
                .bridge
                .lock()
                .unwrap()
                .receive(paired, Instant::now())
                .unwrap(),
            Some(Notice::Paired)
        );
        let worker = Arc::clone(&agent);
        assert_eq!(
            tokio::task::spawn_blocking(move || worker.notice(Notice::Paired))
                .await
                .unwrap(),
            !fail
        );
        if fail {
            assert!(!agent.bridge.lock().unwrap().fresh(Instant::now()));
            assert!(started.lock().unwrap().is_empty());
        } else {
            assert_eq!(started.lock().unwrap().as_slice(), ["I am paired"]);
            assert!(agent.display_snapshot().messages.is_empty());
            agent.receive(state()).unwrap();
            let response = call(
                Arc::clone(&agent),
                json!({"action":"wake","speaker":"enrolled"}),
            )
            .await
            .unwrap();
            assert_eq!(response["announced"], true);
            assert_eq!(
                started.lock().unwrap().as_slice(),
                ["I am paired", "I am listening now"]
            );
        }
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approved_answer_observer_requires_claim_and_native_failure_completes_once_then_revokes() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let gateway = Gateway::default();
        let commands = Arc::clone(&gateway.commands);
        let started = Arc::new(Mutex::new(vec![]));
        let agent = with_speech(
            config(dir.path()),
            gateway,
            Speech {
                fail,
                started: Arc::clone(&started),
            },
        );
        let mut output = state();
        output.authorized_playback = Some("claim".into());
        output.playback = Some(wire::Playback {
            turn: "claim".into(),
            text: "approved answer".into(),
            expires_at: (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339(),
        });
        agent.receive(output).unwrap();
        settled(&agent).await;
        assert_eq!(commands.lock().unwrap().len(), 1);
        assert_eq!(started.lock().unwrap().len(), usize::from(!fail));
        assert_eq!(agent.bridge.lock().unwrap().fresh(Instant::now()), !fail);
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_audio_and_camera_require_exact_current_session_and_support_capture_media_routes() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    config.webrtc = true;
    config.speaker = "null".into();
    let agent = Agent::new(config, Gateway::default());
    crate::adapters::linux::audio::AudioLease::initialize(&agent.config.socket).unwrap();
    agent.configure_media().unwrap();
    let mut output = state();
    output.talk = Some("live".into());
    output.settings[0].camera_enabled = true;
    output.talk_offer = Some(wire::TalkDescription {
        session: "live".into(),
        video: true,
        ..Default::default()
    });
    agent.receive(output).unwrap();
    assert!(agent.media_authorized("live", false));
    assert!(agent.media_authorized("live", true));
    assert!(!agent.media_authorized("other", false));
    agent.play_live("other", vec![0; 640]);
    assert!(crate::adapters::linux::audio::AudioLease::acquire(
        &agent.config.socket,
        true,
        Instant::now() + Duration::from_millis(30),
        &|| true
    )
    .unwrap()
    .is_some());
    agent.play_live("live", vec![0; 640]);
    assert!(crate::adapters::linux::audio::AudioLease::acquire(
        &agent.config.socket,
        true,
        Instant::now() + Duration::from_millis(30),
        &|| true
    )
    .unwrap()
    .is_none());
    call(
        Arc::clone(&agent),
        json!({"action":"talk","session":"live","pcm":"AAA="}),
    )
    .await
    .unwrap();
    use base64::Engine;
    let jpeg = [0xff, 0xd8, 0xff, 0xc0, 0, 8, 8, 0, 1, 0, 1, 1, 0xff, 0xd9];
    call(Arc::clone(&agent),json!({"action":"video","session":"live","jpeg":base64::engine::general_purpose::STANDARD.encode(jpeg)})).await.unwrap();
    // The screen shows the same frame the parent is watching.
    assert_eq!(agent.display_preview(), Some(jpeg.to_vec()));
    let watching = agent.display_snapshot();
    assert_eq!(
        watching.camera,
        crate::domain::display::CameraState::Watching
    );
    assert!(watching.preview);
    let media = agent.media.lock().unwrap().clone().unwrap();
    let opening = media.lock().await;
    tokio::time::timeout(
        Duration::from_millis(200),
        call(
            Arc::clone(&agent),
            json!({"action":"talk","session":"live","pcm":"AAA="}),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    tokio::time::timeout(Duration::from_millis(200),call(Arc::clone(&agent),json!({"action":"video","session":"live","jpeg":base64::engine::general_purpose::STANDARD.encode(jpeg)}))).await.unwrap().unwrap();
    assert!(agent.bridge.lock().unwrap().fresh(Instant::now()));
    drop(opening);
    agent.play_live("live", vec![0]);
    assert!(!agent.bridge.lock().unwrap().fresh(Instant::now()));
    assert_eq!(agent.display_preview(), None);
    assert_eq!(
        agent.display_snapshot().camera,
        crate::domain::display::CameraState::Off
    );
    assert!(crate::adapters::linux::audio::AudioLease::acquire(
        &agent.config.socket,
        true,
        Instant::now() + Duration::from_millis(30),
        &|| true
    )
    .unwrap()
    .is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_media_callbacks_recheck_current_bridge_session_before_native_alsa_output() {
    use crate::adapters::linux::audio::AudioLease;
    use webrtc::{
        api::{media_engine::MediaEngine, APIBuilder},
        media::Sample,
        peer_connection::configuration::RTCConfiguration,
        rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
        track::track_local::{track_local_static_sample::TrackLocalStaticSample, TrackLocal},
    };
    let mut engine = MediaEngine::default();
    engine.register_default_codecs().unwrap();
    let parent = Arc::new(
        APIBuilder::new()
            .with_media_engine(engine)
            .build()
            .new_peer_connection(RTCConfiguration::default())
            .await
            .unwrap(),
    );
    let track = Arc::new(TrackLocalStaticSample::new(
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
        .add_track(track.clone() as Arc<dyn TrackLocal + Send + Sync>)
        .await
        .unwrap();
    let offer = parent.create_offer(None).await.unwrap();
    let mut gathered = parent.gathering_complete_promise().await;
    parent.set_local_description(offer).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), gathered.recv())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    config.webrtc = true;
    config.speaker = "null".into();
    let gateway = Gateway {
        answer: Some(Arc::clone(&parent)),
        ..Default::default()
    };
    let agent = Agent::new(config, gateway);
    AudioLease::initialize(&agent.config.socket).unwrap();
    agent.configure_media().unwrap();
    let media = agent.media.lock().unwrap().clone().unwrap();
    assert!(media
        .lock()
        .await
        .update(Some(wire::TalkDescription {
            session: "unknown".into(),
            sdp: String::new(),
            video: false,
            ice_servers: vec![]
        }))
        .await
        .is_err());
    let offer = wire::TalkDescription {
        session: "live".into(),
        sdp: parent.local_description().await.unwrap().sdp,
        video: false,
        ice_servers: vec![],
    };
    let mut output = state();
    output.talk = Some("live".into());
    output.talk_offer = Some(offer.clone());
    agent.receive(output).unwrap();
    media
        .lock()
        .await
        .update(Some(offer.clone()))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            track
                .write_sample(&Sample {
                    data: vec![0xf8, 0xff, 0xfe].into(),
                    duration: Duration::from_millis(20),
                    ..Default::default()
                })
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            if AudioLease::acquire(
                &agent.config.socket,
                true,
                Instant::now() + Duration::from_millis(2),
                &|| true,
            )
            .unwrap()
            .is_none()
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    agent.fail_closed();
    assert!(AudioLease::acquire(
        &agent.config.socket,
        true,
        Instant::now() + Duration::from_millis(100),
        &|| true
    )
    .unwrap()
    .is_some());
    media.lock().await.close().await;
    drop(agent);
    assert!(media.lock().await.update(Some(offer)).await.is_err());
    parent.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capture_parser_rejects_missing_typed_fields_large_text_and_malformed_media() {
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::new(config(dir.path()), Gateway::default());
    agent.receive(state()).unwrap();
    for value in [
        json!({"action":true}),
        json!({"action":"submit","speaker":"enrolled","turn":"x","session":"x","unexpected":"text"}),
        json!({"action":"submit","speaker":null,"turn":"x","session":"x","text":"text"}),
        json!({"action":"submit","speaker":"enrolled","turn":null,"session":"x","text":"text"}),
        json!({"action":"submit","speaker":"enrolled","turn":"x","session":null,"text":"text"}),
        json!({"action":"submit","speaker":"enrolled","turn":"x","session":"x","text":null}),
        json!({"action":"submit","speaker":"enrolled","turn":"x","session":"x","text":"x".repeat(8001)}),
    ] {
        assert!(call(Arc::clone(&agent), value).await.is_err());
    }
    let mut output = state();
    output.talk = Some("live".into());
    output.settings[0].camera_enabled = true;
    output.talk_offer = Some(wire::TalkDescription {
        session: "live".into(),
        video: true,
        ..Default::default()
    });
    agent.receive(output).unwrap();
    for value in [
        json!({"action":"talk","session":null,"pcm":"AAA="}),
        json!({"action":"talk","session":"live","pcm":null}),
        json!({"action":"talk","session":"live","pcm":"%"}),
        json!({"action":"talk","session":"live","pcm":""}),
        json!({"action":"talk","session":"live","pcm":"AAA="}),
        json!({"action":"video","session":null,"jpeg":"AAA="}),
        json!({"action":"video","session":"live","jpeg":null}),
        json!({"action":"video","session":"live","jpeg":"%"}),
        json!({"action":"video","session":"live","jpeg":"AAA="}),
    ] {
        assert!(call(Arc::clone(&agent), value).await.is_err());
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn display_projection_preserves_only_active_fixed_pair_caption_while_muted_and_status_states_match_authority(
) {
    use crate::domain::display::DisplayState;
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::new(config(dir.path()), Gateway::default());
    let mut output = state();
    output.settings[0].muted = true;
    agent.receive(output).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("state")).unwrap(),
        "muted\n"
    );
    agent
        .display
        .lock()
        .unwrap()
        .speech_started("I am paired", true, Instant::now());
    assert_eq!(agent.display_snapshot().state, DisplayState::Speaking);
    assert_eq!(agent.display_snapshot().messages[0].text, "I am paired");
    assert!(agent.bridge.lock().unwrap().settings.muted);
    agent
        .display
        .lock()
        .unwrap()
        .speech_finished(Instant::now());
    assert_eq!(agent.display_snapshot().state, DisplayState::Muted);
    agent
        .display
        .lock()
        .unwrap()
        .speech_started("private answer", false, Instant::now());
    assert!(agent.display_snapshot().messages.is_empty());
    agent.receive(state()).unwrap();
    agent.bridge.lock().unwrap().speaking = true;
    agent.indicator().unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("state")).unwrap(),
        "speaking\n"
    );
    agent.bridge.lock().unwrap().speaking = false;
    let mut output = state();
    output.talk = Some("live".into());
    agent.receive(output).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("state")).unwrap(),
        "live-talk\n"
    );
    let mut no_indicator = config(dir.path());
    no_indicator.indicator_file = None;
    let agent = Agent::new(no_indicator, Gateway::default());
    agent.receive(state()).unwrap();
    assert!(agent.indicator().is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pending_answer_takes_notice_reservation_atomically_until_approved_audio_finishes() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    struct Handoff {
        stage: Arc<AtomicUsize>,
        release: Arc<AtomicBool>,
    }
    impl crate::application::ports::runtime::SpeechOutput for Handoff {
        fn speak(
            &self,
            _: &Configuration,
            spoken: crate::application::ports::voice::Spoken<'_>,
            _: Instant,
            authorized: &dyn Fn() -> bool,
            started: &dyn Fn(),
        ) -> crate::Result<bool> {
            let text = spoken.text();
            if !authorized() {
                return Ok(false);
            }
            started();
            if text == "I am listening now" {
                self.stage.store(1, Ordering::Release);
                while authorized() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(false)
            } else {
                self.stage.store(2, Ordering::Release);
                while !self.release.load(Ordering::Acquire) && authorized() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(authorized())
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    config.voice_feedback = true;
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let mut agent = Agent::new(config, gateway);
    let stage = Arc::new(AtomicUsize::new(0));
    let release = Arc::new(AtomicBool::new(false));
    Arc::get_mut(&mut agent).unwrap().speech = Arc::new(Handoff {
        stage: Arc::clone(&stage),
        release: Arc::clone(&release),
    });
    agent
        .bridge
        .lock()
        .unwrap()
        .receive(
            crate::adapters::linux::gateway::snapshot(state()),
            Instant::now(),
        )
        .unwrap();
    agent.bridge.lock().unwrap().speech_finished();
    let caller = Arc::clone(&agent);
    let wake = tokio::spawn(async move {
        call(caller, json!({"action":"wake","speaker":"enrolled"}))
            .await
            .unwrap()
    });
    tokio::time::timeout(Duration::from_secs(1), async {
        while stage.load(Ordering::Acquire) < 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut output = state();
    output.authorized_playback = Some("claim".into());
    output.playback = Some(wire::Playback {
        turn: "claim".into(),
        text: "approved queued answer".into(),
        expires_at: (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339(),
    });
    agent.receive(output).unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while stage.load(Ordering::Acquire) < 2 {
            assert!(agent.bridge.lock().unwrap().speaking);
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        call(Arc::clone(&agent), json!({"action":"settings"}))
            .await
            .unwrap()["paused"],
        true
    );
    assert!(agent.pending.lock().unwrap().is_empty());
    release.store(true, Ordering::Release);
    assert_eq!(wake.await.unwrap()["announced"], false);
    settled(&agent).await;
    assert_eq!(
        commands
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, Command::Complete(_)))
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn indicator_io_failure_cancels_reserved_notice_and_can_recover_on_next_authenticated_snapshot(
) {
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    config.voice_feedback = true;
    config.indicator_file = Some(dir.path().join("missing/state"));
    let started = Arc::new(Mutex::new(vec![]));
    let agent = with_speech(
        config,
        Gateway::default(),
        Speech {
            fail: false,
            started: Arc::clone(&started),
        },
    );
    agent
        .bridge
        .lock()
        .unwrap()
        .receive(
            crate::adapters::linux::gateway::snapshot(state()),
            Instant::now(),
        )
        .unwrap();
    agent.bridge.lock().unwrap().speech_finished();
    assert!(call(
        Arc::clone(&agent),
        json!({"action":"wake","speaker":"enrolled"})
    )
    .await
    .is_err());
    assert!(!agent.bridge.lock().unwrap().speaking);
    assert!(!agent.bridge.lock().unwrap().fresh(Instant::now()));
    assert!(started.lock().unwrap().is_empty());
    std::fs::create_dir(dir.path().join("missing")).unwrap();
    agent.receive(state()).unwrap();
    assert!(agent.bridge.lock().unwrap().capture_allowed(Instant::now()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_authenticated_event_launches_one_fixed_pair_worker_and_never_repeats_on_heartbeat() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    config.voice_feedback = true;
    let started = Arc::new(Mutex::new(vec![]));
    let agent = with_speech(
        config,
        Gateway::default(),
        Speech {
            fail: false,
            started: Arc::clone(&started),
        },
    );
    agent.receive(state()).unwrap();
    settled(&agent).await;
    agent.receive(state()).unwrap();
    assert_eq!(started.lock().unwrap().as_slice(), ["I am paired"]);
    agent.fail_closed();
    agent.receive(state()).unwrap();
    assert_eq!(started.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capture_settings_hide_live_media_authority_while_parent_microphone_is_muted() {
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::new(config(dir.path()), Gateway::default());
    let mut output = state();
    output.settings[0].muted = true;
    output.settings[0].camera_enabled = true;
    output.talk = Some("live".into());
    output.talk_offer = Some(wire::TalkDescription {
        session: "live".into(),
        video: true,
        ..Default::default()
    });
    agent.receive(output).unwrap();
    let settings = call(agent, json!({"action":"settings"})).await.unwrap();
    assert_eq!(settings["muted"], true);
    assert_eq!(settings["camera_enabled"], false);
    assert!(settings["talk"].is_null());
    assert!(settings["camera_session"].is_null());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn captions_switch_from_the_hub_hides_conversation_text_but_keeps_status() {
    use crate::domain::display::DisplayState;
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::new(config(dir.path()), Gateway::default());
    agent.receive(state()).unwrap();
    assert!(agent.bridge.lock().unwrap().settings.captions_enabled);
    agent.display.lock().unwrap().speech_started(
        "Sunlight scatters in the air.",
        false,
        Instant::now(),
    );
    assert_eq!(
        agent.display_snapshot().messages[0].text,
        "Sunlight scatters in the air."
    );
    let mut off = state();
    off.settings[0].captions_enabled = false;
    agent.receive(off).unwrap();
    assert!(!agent.bridge.lock().unwrap().settings.captions_enabled);
    let hidden = agent.display_snapshot();
    assert!(hidden.messages.is_empty());
    assert_eq!(hidden.state, DisplayState::Speaking);
    agent
        .display
        .lock()
        .unwrap()
        .speech_finished(Instant::now());
    let turn = uuid::Uuid::new_v4().to_string();
    let accepted = call(
        Arc::clone(&agent),
        json!({"action":"submit","speaker":"enrolled","turn":turn,"session":turn,"text":"Why is the sky blue?"}),
    )
    .await
    .unwrap();
    assert_eq!(accepted, json!({"ok":true}));
    let waiting = agent.display_snapshot();
    assert!(waiting.messages.is_empty());
    assert_eq!(waiting.state, DisplayState::Waiting);
    agent.receive(state()).unwrap();
    agent
        .display
        .lock()
        .unwrap()
        .speech_started("Shown with captions", false, Instant::now());
    assert_eq!(
        agent.display_snapshot().messages[0].text,
        "Shown with captions"
    );
}

#[derive(Default)]
struct Volume {
    levels: Mutex<Vec<u8>>,
    fail: bool,
}
impl crate::application::ports::display::VolumeControl for Volume {
    fn get(&self) -> crate::Result<u8> {
        if self.fail {
            Err("no mixer".into())
        } else {
            Ok(40)
        }
    }
    fn set(&self, level: u8) -> crate::Result<()> {
        if self.fail {
            return Err("no mixer".into());
        }
        self.levels.lock().unwrap().push(level);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn screen_mutes_only_itself_and_keeps_its_volume_across_restarts() {
    use crate::{
        application::ports::display::ScreenPreferencesRepository,
        domain::display::{CameraState, DisplayState, MuteSource, ScreenControl},
        repositories::screen::FileScreenPreferences,
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FileScreenPreferences::new(dir.path().join("screen.json")));
    let volume = Arc::new(Volume::default());
    let agent = Agent::with_screen(
        config(dir.path()),
        Gateway::default(),
        store.clone(),
        volume.clone(),
        Arc::new(Network::default()),
    );
    agent.receive(state()).unwrap();
    let ready = agent.display_snapshot();
    assert_eq!(ready.wake_word, "hey buddy");
    assert_eq!(ready.volume, 40);
    assert_eq!(ready.mute, MuteSource::None);
    assert_eq!(ready.camera, CameraState::Off);
    assert!(!ready.preview);

    agent.screen_control(ScreenControl::Mute).unwrap();
    let muted = agent.display_snapshot();
    assert_eq!(muted.state, DisplayState::Muted);
    assert_eq!(muted.mute, MuteSource::Screen);
    let settings = call(Arc::clone(&agent), json!({"action":"settings"}))
        .await
        .unwrap();
    assert_eq!(settings["muted"], true);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("state")).unwrap(),
        "muted\n"
    );
    agent.screen_control(ScreenControl::Unmute).unwrap();
    assert_eq!(agent.display_snapshot().mute, MuteSource::None);

    // A parent's mute cannot be lifted from the screen.
    let mut parent = state();
    parent.settings[0].muted = true;
    parent.settings[0].camera_enabled = true;
    agent.receive(parent).unwrap();
    agent.screen_control(ScreenControl::Unmute).unwrap();
    let held = agent.display_snapshot();
    assert_eq!(held.mute, MuteSource::Parent);
    assert_eq!(held.state, DisplayState::Muted);
    assert_eq!(held.camera, CameraState::On);
    assert!(agent.bridge.lock().unwrap().settings.muted);

    agent
        .screen_control(ScreenControl::Theme(crate::domain::display::Theme::Dark))
        .unwrap();
    assert_eq!(
        agent.display_snapshot().theme,
        crate::domain::display::Theme::Dark
    );
    agent.screen_control(ScreenControl::Volume(70)).unwrap();
    assert!(agent.screen_control(ScreenControl::Volume(101)).is_err());
    assert_eq!(agent.display_snapshot().volume, 70);
    assert_eq!(*volume.levels.lock().unwrap(), vec![70]);
    agent.screen_control(ScreenControl::Mute).unwrap();
    let saved = store.load().unwrap().unwrap();
    assert_eq!(saved.volume, Some(70));
    assert!(saved.muted);
    assert_eq!(saved.theme, crate::domain::display::Theme::Dark);

    let restarted = Agent::with_screen(
        config(dir.path()),
        Gateway::default(),
        store.clone(),
        volume.clone(),
        Arc::new(Network::default()),
    );
    assert!(restarted.bridge.lock().unwrap().screen_muted);
    assert_eq!(*volume.levels.lock().unwrap(), vec![70, 70]);
    restarted.receive(state()).unwrap();
    assert_eq!(restarted.display_snapshot().mute, MuteSource::Screen);
    // With the screen turned off nothing could lift that mute, so it is not restored.
    let headless = Agent::with_screen(
        Configuration {
            display_enabled: false,
            display_uid: None,
            ..config(dir.path())
        },
        Gateway::default(),
        store.clone(),
        volume.clone(),
        Arc::new(Network::default()),
    );
    assert!(!headless.bridge.lock().unwrap().screen_muted);
    headless.receive(state()).unwrap();
    let settings = call(Arc::clone(&headless), json!({"action":"settings"}))
        .await
        .unwrap();
    assert_eq!(settings["muted"], false);

    let broken = Arc::new(Volume {
        fail: true,
        ..Volume::default()
    });
    let unmixed = Agent::with_screen(
        config(dir.path()),
        Gateway::default(),
        store,
        broken,
        Arc::new(Network::default()),
    );
    unmixed.receive(state()).unwrap();
    assert_eq!(unmixed.display_snapshot().volume, 0);
    assert!(unmixed.screen_control(ScreenControl::Volume(20)).is_err());
    unmixed.fail_closed();
    let offline = unmixed.display_snapshot();
    assert_eq!(offline.state, DisplayState::Offline);
    assert!(offline.wake_word.is_empty());
}

#[derive(Default)]
struct Network {
    joined: Mutex<Vec<(String, Option<String>)>>,
    refuse: bool,
    /// What the network manager says this device is called, if it answers at all.
    hostname: Option<String>,
}
impl crate::application::ports::network::NetworkControl for Network {
    fn status(&self) -> crate::Result<crate::domain::network::NetworkStatus> {
        if self.refuse {
            return Err("no network manager".into());
        }
        Ok(crate::domain::network::NetworkStatus {
            ssid: "Home".into(),
            internet: crate::domain::network::Internet::None,
        })
    }
    fn scan(&self) -> crate::Result<Vec<crate::domain::network::WifiNetwork>> {
        Ok(vec![])
    }
    fn hostname(&self) -> crate::Result<String> {
        self.hostname.clone().ok_or_else(|| "no hostname".into())
    }
    fn join(&self, ssid: &str, password: Option<&str>) -> crate::Result<()> {
        if self.refuse {
            return Err("refused".into());
        }
        self.joined
            .lock()
            .unwrap()
            .push((ssid.into(), password.map(Into::into)));
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn screen_wifi_needs_the_hub_to_accept_the_pin_and_reports_internet() {
    use crate::domain::network::{Internet, JoinFailure, WifiJoin};
    let dir = tempfile::tempdir().unwrap();
    let make = |pin: Option<tonic::Code>, network: Arc<Network>| {
        Agent::with_screen(
            config(dir.path()),
            Gateway {
                pin,
                ..Gateway::default()
            },
            Arc::new(crate::repositories::screen::FileScreenPreferences::new(
                dir.path().join("screen.json"),
            )),
            Arc::new(Volume::default()),
            network,
        )
    };
    let join = || WifiJoin::new("Cafe", Some("correct horse"), "1234").unwrap();
    let network = Arc::new(Network::default());
    let agent = make(None, network.clone());
    let mut settings = state();
    settings.settings[0].screen_pin_set = true;
    agent.receive(settings).unwrap();
    let before = agent.display_snapshot().network;
    assert_eq!(before.ssid, "");
    assert!(before.pin_set);
    let joining = Arc::clone(&agent);
    tokio::task::spawn_blocking(move || joining.wifi_join(join()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        *network.joined.lock().unwrap(),
        vec![("Cafe".to_owned(), Some("correct horse".to_owned()))]
    );
    let after = agent.display_snapshot().network;
    assert_eq!(after.ssid, "Home");
    assert_eq!(after.internet, Internet::None);
    assert!(agent.wifi_scan().unwrap().is_empty());
    for (code, failure) in [
        (tonic::Code::PermissionDenied, JoinFailure::Pin),
        (tonic::Code::ResourceExhausted, JoinFailure::Locked),
        (tonic::Code::Unavailable, JoinFailure::Failed),
    ] {
        let refused = Arc::new(Network::default());
        let agent = make(Some(code), refused.clone());
        let result = tokio::task::spawn_blocking(move || agent.wifi_join(join()))
            .await
            .unwrap();
        assert_eq!(result, Err(failure));
        assert!(refused.joined.lock().unwrap().is_empty());
    }
    let broken = Arc::new(Network {
        refuse: true,
        ..Network::default()
    });
    let agent = make(None, broken);
    agent.refresh_network();
    assert_eq!(agent.display_snapshot().network.internet, Internet::Unknown);
    let failing = Arc::clone(&agent);
    assert_eq!(
        tokio::task::spawn_blocking(move || failing.wifi_join(join()))
            .await
            .unwrap(),
        Err(JoinFailure::Failed)
    );
    let watched = make(None, Arc::new(Network::default()));
    watched.watch_network();
    for _ in 0..100 {
        if watched.display_snapshot().network.ssid == "Home" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(watched.display_snapshot().network.ssid, "Home");
    drop(watched);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn updater_status_is_reported_and_installs_are_asked_for_only_when_allowed() {
    use crate::domain::update::UpdateRequest;
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let mut configuration = config(dir.path());
    let status = dir.path().join("status.json");
    let request = dir.path().join("update-request");
    configuration.update_status_file = Some(status.clone());
    configuration.update_request_file = Some(request.clone());
    let agent = Agent::new(configuration, gateway);
    let refresh = |agent: &Arc<Agent>| {
        let agent = Arc::clone(agent);
        tokio::task::spawn_blocking(move || agent.refresh_updates(Instant::now()))
    };
    let written = || {
        std::fs::read(&request)
            .ok()
            .map(|body| UpdateRequest::parse(&body).unwrap())
    };
    std::fs::write(
        &status,
        br#"{"installed":"v0.1.1","available":"v0.1.2","state":"available"}"#,
    )
    .unwrap();
    std::fs::write(&request, br#"{"apply":true,"automatic":true,"idle":true}"#).unwrap();
    // Nothing is reported before the hub has been heard from.
    refresh(&agent).await.unwrap().unwrap();
    assert!(commands.lock().unwrap().is_empty());
    assert!(written().unwrap().apply);
    // Automatic updates off: report, but do not ask.
    agent.receive(state()).unwrap();
    refresh(&agent).await.unwrap().unwrap();
    {
        let sent = commands.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(matches!(
            &sent[0],
            Command::ReportVersions(report)
                if report.installed == "v0.1.1"
                    && report.available == "v0.1.2"
                    && report.state == wire::UpdateState::Available as i32
        ));
    }
    // A request an earlier agent run left behind is replaced.
    assert!(!written().unwrap().apply);
    // The hub has the report and a parent turned automatic updates on.
    let mut on = state();
    let settings = &mut on.settings[0];
    settings.auto_update = true;
    settings.installed_version = "v0.1.1".into();
    settings.available_version = "v0.1.2".into();
    settings.update_state = wire::UpdateState::Available as i32;
    agent.receive(on.clone()).unwrap();
    refresh(&agent).await.unwrap().unwrap();
    assert_eq!(commands.lock().unwrap().len(), 1);
    assert_eq!(
        written(),
        Some(UpdateRequest {
            apply: true,
            automatic: true,
            idle: true,
        })
    );
    // A wake word or a question withdraws "idle" at once, not at the next refresh.
    agent.activity(Instant::now());
    assert_eq!(
        written(),
        Some(UpdateRequest {
            apply: true,
            automatic: true,
            idle: false,
        })
    );
    refresh(&agent).await.unwrap().unwrap();
    assert!(!written().unwrap().idle);
    // A live talk makes the Buddy busy.
    let mut talking = on.clone();
    talking.talk = Some("session".into());
    agent.receive(talking).unwrap();
    refresh(&agent).await.unwrap().unwrap();
    assert!(!written().unwrap().idle);
    // Switching automatic updates off withdraws the request.
    let mut off = on.clone();
    off.settings[0].auto_update = false;
    agent.receive(off).unwrap();
    refresh(&agent).await.unwrap().unwrap();
    assert!(!written().unwrap().apply);
    // A refused report is an error; an unreadable status reports nothing.
    std::fs::write(&status, b"not json").unwrap();
    agent.receive(on).unwrap();
    refresh(&agent).await.unwrap().unwrap();
    assert_eq!(commands.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn update_reporting_is_off_without_a_status_file_and_refusals_surface() {
    let dir = tempfile::tempdir().unwrap();
    let mut configuration = config(dir.path());
    configuration.update_status_file = None;
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let agent = Agent::new(configuration, gateway);
    agent.receive(state()).unwrap();
    let probe = Arc::clone(&agent);
    tokio::task::spawn_blocking(move || probe.refresh_updates(Instant::now()))
        .await
        .unwrap()
        .unwrap();
    assert!(commands.lock().unwrap().is_empty());
    let mut configuration = config(dir.path());
    let status = dir.path().join("status.json");
    std::fs::write(
        &status,
        br#"{"installed":"v1","available":"v1","state":"current"}"#,
    )
    .unwrap();
    configuration.update_status_file = Some(status);
    configuration.update_request_file = Some(dir.path().join("missing/update-request"));
    let refusing = Agent::new(
        configuration,
        Gateway {
            fail: true,
            ..Default::default()
        },
    );
    refusing.receive(state()).unwrap();
    let probe = Arc::clone(&refusing);
    assert!(
        tokio::task::spawn_blocking(move || probe.refresh_updates(Instant::now()))
            .await
            .unwrap()
            .is_err()
    );
}

fn submit(text: &str) -> Value {
    json!({"action":"submit","speaker":"enrolled","turn":"x","session":"x","text":text})
}
fn screened(dir: &std::path::Path, gateway: Gateway, speech: Speech) -> (Arc<Agent>, Arc<Volume>) {
    let volume = Arc::new(Volume::default());
    let mut agent = Agent::with_screen(
        config(dir),
        gateway,
        Arc::new(crate::repositories::screen::FileScreenPreferences::new(
            dir.join("screen.json"),
        )),
        volume.clone(),
        Arc::new(Network::default()),
    );
    Arc::get_mut(&mut agent).unwrap().speech = Arc::new(speech);
    (agent, volume)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn basic_actions_are_answered_on_the_device_and_never_become_questions() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let started = Arc::new(Mutex::new(vec![]));
    let agent = with_speech(
        config(dir.path()),
        gateway,
        Speech {
            fail: false,
            started: Arc::clone(&started),
        },
    );
    agent.receive(state()).unwrap();
    let response = call(
        Arc::clone(&agent),
        submit("what is thirty seven times forty eight"),
    )
    .await
    .unwrap();
    assert_eq!(response, json!({"ok":true}));
    settled(&agent).await;
    assert_eq!(started.lock().unwrap().as_slice(), ["The answer is 1776."]);
    {
        let commands = commands.lock().unwrap();
        assert!(
            matches!(&commands[..], [Command::ActionSpoken(spoken)] if spoken.text == "The answer is 1776.")
        );
    }
    let messages: Vec<_> = agent
        .display_snapshot()
        .messages
        .into_iter()
        .map(|message| message.text)
        .collect();
    assert_eq!(
        messages,
        [
            "what is thirty seven times forty eight",
            "The answer is 1776."
        ]
    );
    // An ordinary question still goes to the hub for approval.
    call(Arc::clone(&agent), submit("why is the sky blue"))
        .await
        .unwrap();
    assert!(matches!(
        commands.lock().unwrap().last(),
        Some(Command::Submit(question)) if question.text == "why is the sky blue"
    ));
    assert_eq!(started.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn voice_volume_and_mute_use_the_screen_controls() {
    use crate::{
        application::ports::display::ScreenPreferencesRepository,
        domain::display::{DisplayState, MuteSource},
    };
    let dir = tempfile::tempdir().unwrap();
    let started = Arc::new(Mutex::new(vec![]));
    let (agent, volume) = screened(
        dir.path(),
        Gateway::default(),
        Speech {
            fail: false,
            started: Arc::clone(&started),
        },
    );
    agent.receive(state()).unwrap();
    call(Arc::clone(&agent), submit("louder")).await.unwrap();
    settled(&agent).await;
    assert_eq!(*volume.levels.lock().unwrap(), vec![50]);
    assert_eq!(agent.display_snapshot().volume, 50);
    call(Arc::clone(&agent), submit("volume twenty"))
        .await
        .unwrap();
    settled(&agent).await;
    assert_eq!(*volume.levels.lock().unwrap(), vec![50, 20]);
    call(Arc::clone(&agent), submit("stop listening"))
        .await
        .unwrap();
    settled(&agent).await;
    assert_eq!(
        started.lock().unwrap().as_slice(),
        [
            "Volume 50.",
            "Volume 20.",
            "Okay, I will stop listening. You can turn me back on from my screen."
        ]
    );
    // A mute made at the screen, saved like one, undone only there.
    let snapshot = agent.display_snapshot();
    assert_eq!(snapshot.mute, MuteSource::Screen);
    assert_eq!(snapshot.state, DisplayState::Muted);
    let saved =
        crate::repositories::screen::FileScreenPreferences::new(dir.path().join("screen.json"))
            .load()
            .unwrap()
            .unwrap();
    assert!(saved.muted);
    assert_eq!(saved.volume, Some(20));
    // Muted, nothing more is heard.
    assert!(call(Arc::clone(&agent), submit("louder")).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timers_ring_on_the_device_when_it_may_speak() {
    use crate::domain::display::ScreenControl;
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let started = Arc::new(Mutex::new(vec![]));
    let (agent, _) = screened(
        dir.path(),
        gateway,
        Speech {
            fail: false,
            started: Arc::clone(&started),
        },
    );
    agent.receive(state()).unwrap();
    call(Arc::clone(&agent), submit("set a timer for ten seconds"))
        .await
        .unwrap();
    settled(&agent).await;
    agent.ring_timers(Instant::now());
    assert!(!agent.bridge.lock().unwrap().speaking);
    // Finished while muted at the screen: it waits.
    agent.screen_control(ScreenControl::Mute).unwrap();
    let finished = Instant::now() + Duration::from_secs(11);
    agent.ring_timers(finished);
    assert!(!agent.bridge.lock().unwrap().speaking);
    agent.screen_control(ScreenControl::Unmute).unwrap();
    agent.ring_timers(finished);
    settled(&agent).await;
    agent.ring_timers(finished);
    settled(&agent).await;
    assert_eq!(
        started.lock().unwrap().as_slice(),
        [
            "Okay, a 10 second timer, starting now.",
            "Your 10 second timer is done."
        ]
    );
    assert!(matches!(
        commands.lock().unwrap().last(),
        Some(Command::ActionSpoken(spoken)) if spoken.text == "Your 10 second timer is done."
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_action_never_talks_over_an_approved_answer_and_a_voice_failure_fails_closed() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let gateway = Gateway::default();
        let commands = Arc::clone(&gateway.commands);
        let started = Arc::new(Mutex::new(vec![]));
        let agent = with_speech(
            config(dir.path()),
            gateway,
            Speech {
                fail,
                started: Arc::clone(&started),
            },
        );
        let mut waiting = state();
        waiting.authorized_playback = Some("claim".into());
        agent.receive(waiting).unwrap();
        // An approved answer holds the speaker: the action is done but not spoken.
        call(Arc::clone(&agent), submit("what time is it"))
            .await
            .unwrap();
        settled(&agent).await;
        assert!(commands.lock().unwrap().is_empty());
        agent.receive(state()).unwrap();
        call(Arc::clone(&agent), submit("what time is it"))
            .await
            .unwrap();
        settled(&agent).await;
        assert_eq!(started.lock().unwrap().len(), usize::from(!fail));
        assert_eq!(agent.bridge.lock().unwrap().fresh(Instant::now()), !fail);
    }
}

/// A hub snapshot for a FamBuddy whose camera and license allow reading as asked.
fn reading_state(licensed: bool, camera: bool) -> wire::GatewayOutput {
    let mut output = state();
    output.settings[0].camera_enabled = camera;
    if licensed {
        output.settings[0].license = Some(wire::LicenseStatus {
            state: wire::LicenseState::Valid as i32,
            features: vec![fambuddy::domain::license::ON_DEVICE_AI.into()],
            ..Default::default()
        });
    }
    output
}
fn reader(dir: &std::path::Path, reading: bool) -> Configuration {
    Configuration {
        reading,
        ..config(dir)
    }
}
fn indicator(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("state")).unwrap()
}
async fn offered(agent: &Arc<Agent>) -> Value {
    call(Arc::clone(agent), json!({"action":"settings"}))
        .await
        .unwrap()["still"]
        .clone()
}
fn questions(commands: &Arc<Mutex<Vec<Command>>>) -> Vec<wire::SubmitQuestion> {
    commands
        .lock()
        .unwrap()
        .iter()
        .filter_map(|command| match command {
            Command::Submit(question) => Some(question.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_is_refused_with_a_fixed_sentence_without_camera_license_or_permission() {
    use crate::application::services::reading::{CAMERA_OFF, NO_CAMERA, UNLICENSED};
    for (camera, licensed, enabled, sentence) in [
        (false, true, true, NO_CAMERA),
        (true, false, true, UNLICENSED),
        (true, true, false, CAMERA_OFF),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let gateway = Gateway::default();
        let commands = Arc::clone(&gateway.commands);
        let started = Arc::new(Mutex::new(vec![]));
        let agent = with_speech(
            reader(dir.path(), camera),
            gateway,
            Speech {
                fail: false,
                started: Arc::clone(&started),
            },
        );
        agent.receive(reading_state(licensed, enabled)).unwrap();
        let response = call(Arc::clone(&agent), submit("please read this"))
            .await
            .unwrap();
        assert_eq!(response, json!({"ok":true}));
        settled(&agent).await;
        assert_eq!(started.lock().unwrap().as_slice(), [sentence]);
        assert!(questions(&commands).is_empty());
        assert_eq!(offered(&agent).await, Value::Null);
        assert_eq!(indicator(dir.path()), "local-listening\n");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_is_read_from_one_offered_photo_and_its_text_goes_to_the_hub_once() {
    use crate::application::services::reading::{BUSY, CUE};
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let started = Arc::new(Mutex::new(vec![]));
    let agent = with_speech(
        reader(dir.path(), true),
        gateway,
        Speech {
            fail: false,
            started: Arc::clone(&started),
        },
    );
    agent.receive(reading_state(true, true)).unwrap();
    call(Arc::clone(&agent), submit("read this")).await.unwrap();
    settled(&agent).await;
    // The cue is said; then one photo is offered under a one-time id.
    assert_eq!(started.lock().unwrap().as_slice(), [CUE]);
    assert_eq!(indicator(dir.path()), "reading\n");
    let id = offered(&agent).await;
    let id = id.as_str().unwrap().to_owned();
    assert!(uuid::Uuid::parse_str(&id).is_ok());
    // Asked again meanwhile: one reading at a time.
    call(Arc::clone(&agent), submit("solve this"))
        .await
        .unwrap();
    settled(&agent).await;
    assert_eq!(started.lock().unwrap().as_slice(), [CUE, BUSY]);
    // A text for another request is ignored; the right one goes to the hub.
    let reading =
        |request: &str| json!({"action":"reading","request":request,"text":"The cat\nsat. |"});
    assert_eq!(
        call(Arc::clone(&agent), reading("other")).await.unwrap(),
        json!({"ok":true})
    );
    assert!(questions(&commands).is_empty());
    call(Arc::clone(&agent), reading(&id)).await.unwrap();
    let asked = questions(&commands);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].speaker, "enrolled");
    assert_eq!(asked[0].text, "read this");
    assert_eq!(
        asked[0].reading,
        Some(wire::CameraReading {
            task: wire::ReadingTask::ReadOut as i32,
            text: "The cat sat.".into(),
        })
    );
    // Once only, and nothing more is offered.
    call(Arc::clone(&agent), reading(&id)).await.unwrap();
    assert_eq!(questions(&commands).len(), 1);
    assert_eq!(offered(&agent).await, Value::Null);
    assert_eq!(indicator(dir.path()), "local-listening\n");
    // Nothing is said for it: the answer waits for a parent's approval.
    assert_eq!(started.lock().unwrap().len(), 2);
    // Malformed or oversized texts are refused.
    assert!(call(
        Arc::clone(&agent),
        json!({"action":"reading","request":id,"text":"x".repeat(5000)})
    )
    .await
    .is_err());
    agent.receive(reading_state(true, true)).unwrap();
    assert!(call(
        Arc::clone(&agent),
        json!({"action":"reading","request":1,"text":"x"})
    )
    .await
    .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_readable_late_or_after_a_mute_never_reaches_the_hub() {
    use crate::application::services::reading::{CUE, DEADLINE, UNREADABLE};
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let started = Arc::new(Mutex::new(vec![]));
    let agent = with_speech(
        reader(dir.path(), true),
        gateway,
        Speech {
            fail: false,
            started: Arc::clone(&started),
        },
    );
    agent.receive(reading_state(true, true)).unwrap();
    // Nothing readable: the fixed sentence, without approval.
    call(Arc::clone(&agent), submit("help me with this"))
        .await
        .unwrap();
    settled(&agent).await;
    let id = offered(&agent).await.as_str().unwrap().to_owned();
    call(
        Arc::clone(&agent),
        json!({"action":"reading","request":id,"text":" ~~ | "}),
    )
    .await
    .unwrap();
    settled(&agent).await;
    assert_eq!(started.lock().unwrap().as_slice(), [CUE, UNREADABLE]);
    // No text in time: the same sentence.
    *agent.reading.lock().unwrap() = Default::default();
    call(Arc::clone(&agent), submit("solve this"))
        .await
        .unwrap();
    settled(&agent).await;
    agent.expire_reading(Instant::now() + DEADLINE);
    settled(&agent).await;
    assert_eq!(
        started.lock().unwrap().as_slice(),
        [CUE, UNREADABLE, CUE, UNREADABLE]
    );
    // Muted after the photo was offered: the text is dropped and nothing is said.
    *agent.reading.lock().unwrap() = Default::default();
    call(Arc::clone(&agent), submit("solve this"))
        .await
        .unwrap();
    settled(&agent).await;
    let id = offered(&agent).await.as_str().unwrap().to_owned();
    let mut muted = reading_state(true, true);
    muted.settings[0].muted = true;
    agent.receive(muted).unwrap();
    call(
        Arc::clone(&agent),
        json!({"action":"reading","request":id,"text":"2x + 3 = 7"}),
    )
    .await
    .unwrap();
    assert!(questions(&commands).is_empty());
    assert_eq!(started.lock().unwrap().len(), 5);
    // Losing authority ends a reading at once.
    agent.receive(reading_state(true, true)).unwrap();
    *agent.reading.lock().unwrap() = Default::default();
    call(Arc::clone(&agent), submit("solve this"))
        .await
        .unwrap();
    settled(&agent).await;
    agent.fail_closed();
    assert!(!agent.reading.lock().unwrap().active());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn help_with_a_page_goes_to_the_hub_as_a_help_reading_and_a_refusal_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway {
        fail: true,
        ..Gateway::default()
    };
    let commands = Arc::clone(&gateway.commands);
    let agent = with_speech(
        reader(dir.path(), true),
        gateway,
        Speech {
            fail: false,
            started: Arc::new(Mutex::new(vec![])),
        },
    );
    agent.receive(reading_state(true, true)).unwrap();
    call(Arc::clone(&agent), submit("what is the answer to this"))
        .await
        .unwrap();
    settled(&agent).await;
    let id = offered(&agent).await.as_str().unwrap().to_owned();
    assert!(call(
        Arc::clone(&agent),
        json!({"action":"reading","request":id,"text":"37 x 48 ="}),
    )
    .await
    .is_err());
    let asked = questions(&commands);
    assert_eq!(asked[0].text, "what is the answer to this");
    assert_eq!(
        asked[0].reading.as_ref().unwrap().task,
        wire::ReadingTask::Help as i32
    );
    assert!(!agent.bridge.lock().unwrap().fresh(Instant::now()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_screen_change_is_applied_once_like_a_tap_and_the_screen_reported() {
    use crate::{
        application::ports::display::ScreenPreferencesRepository,
        domain::display::{ScreenControl, Theme},
    };
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let speech = || Speech {
        fail: false,
        started: Arc::new(Mutex::new(vec![])),
    };
    let (agent, volume) = screened(dir.path(), gateway, speech());
    let refresh = |agent: &Arc<Agent>| {
        let agent = Arc::clone(agent);
        tokio::task::spawn_blocking(move || agent.refresh_screen(Instant::now()))
    };
    let reports = || {
        commands
            .lock()
            .unwrap()
            .iter()
            .filter_map(|command| match command {
                Command::ReportScreen(report) => Some(report.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let with_screen = |screen: wire::ScreenStatus| {
        let mut output = state();
        output.settings[0].screen = Some(screen);
        output
    };
    let change = wire::ScreenRequest {
        id: "change".into(),
        volume: Some(35),
        theme: wire::ScreenTheme::Dark as i32,
        unmute: true,
    };
    let waiting = wire::ScreenStatus {
        reported: true,
        volume: 40,
        theme: wire::ScreenTheme::Light as i32,
        muted: true,
        request: Some(change),
    };
    // Nothing is applied or reported before the hub has been heard from.
    refresh(&agent).await.unwrap().unwrap();
    assert!(reports().is_empty());
    agent.screen_control(ScreenControl::Mute).unwrap();
    agent.receive(with_screen(waiting.clone())).unwrap();
    refresh(&agent).await.unwrap().unwrap();
    // Applied like taps on the screen: volume, theme and the screen's mute.
    assert_eq!(*volume.levels.lock().unwrap(), vec![35]);
    let saved =
        crate::repositories::screen::FileScreenPreferences::new(dir.path().join("screen.json"))
            .load()
            .unwrap()
            .unwrap();
    assert_eq!(
        (saved.volume, saved.theme, saved.muted),
        (Some(35), Theme::Dark, false)
    );
    let sent = reports();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (
            sent[0].request.as_str(),
            sent[0].volume,
            sent[0].theme,
            sent[0].muted
        ),
        ("change", 35, wire::ScreenTheme::Dark as i32, false)
    );
    // The hub has not cleared it yet, and a tap changed the volume since: the change is
    // reported again but never applied over the tap.
    agent.screen_control(ScreenControl::Volume(60)).unwrap();
    refresh(&agent).await.unwrap().unwrap();
    assert_eq!(*volume.levels.lock().unwrap(), vec![35, 60]);
    let sent = reports();
    assert_eq!(sent.len(), 2);
    assert_eq!((sent[1].request.as_str(), sent[1].volume), ("change", 60));
    // The hub has the screen as it is: nothing to report.
    agent
        .receive(with_screen(wire::ScreenStatus {
            reported: true,
            volume: 60,
            theme: wire::ScreenTheme::Dark as i32,
            muted: false,
            request: None,
        }))
        .unwrap();
    refresh(&agent).await.unwrap().unwrap();
    assert_eq!(reports().len(), 2);
    // A report the hub refuses is an error, but the change is still applied only once.
    let dir = tempfile::tempdir().unwrap();
    let (refusing, volume) = screened(
        dir.path(),
        Gateway {
            fail: true,
            ..Default::default()
        },
        speech(),
    );
    refusing.receive(with_screen(waiting.clone())).unwrap();
    assert!(refresh(&refusing).await.unwrap().is_err());
    assert!(refresh(&refusing).await.unwrap().is_err());
    assert_eq!(*volume.levels.lock().unwrap(), vec![35]);
    // The watcher applies and reports without being asked.
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let watched_commands = Arc::clone(&gateway.commands);
    let (watched, volume) = screened(dir.path(), gateway, speech());
    watched.receive(with_screen(waiting)).unwrap();
    watched.watch_screen();
    for _ in 0..200 {
        if !volume.levels.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(*volume.levels.lock().unwrap(), vec![35]);
    for _ in 0..200 {
        if watched_commands
            .lock()
            .unwrap()
            .iter()
            .any(|command| matches!(command, Command::ReportScreen(_)))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(watched_commands.lock().unwrap().iter().any(
        |command| matches!(command, Command::ReportScreen(report) if report.request == "change")
    ));
    drop(watched);
}

/// The hub's settings with a parent's request to enroll a voice.
fn enrolling(id: &str, muted: bool, stage: wire::EnrollmentStage) -> wire::GatewayOutput {
    let mut output = state();
    output.settings[0].muted = muted;
    output.settings[0].enrollment = Some(wire::VoiceEnrollment {
        id: id.into(),
        stage: stage as i32,
        message: String::new(),
        expires_at: (chrono::Utc::now() + chrono::Duration::seconds(120)).to_rfc3339(),
        speaker: String::new(),
    });
    output
}
fn enrollment_reports(commands: &Mutex<Vec<Command>>) -> Vec<Command> {
    commands
        .lock()
        .unwrap()
        .iter()
        .filter(|command| {
            matches!(
                command,
                Command::ReportEnrollment(_) | Command::SubmitEnrollment(_)
            )
        })
        .cloned()
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_enrollment_request_is_offered_while_muted_and_its_vectors_sent_once() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let agent = Agent::new(config(dir.path()), gateway);
    let id = uuid::Uuid::new_v4().to_string();
    let offered = |agent: &Arc<Agent>| {
        let agent = Arc::clone(agent);
        async move { call(agent, json!({"action":"settings"})).await.unwrap()["enroll"].clone() }
    };
    let good = vec![vec![0.1; 128]; 3];
    // Never offered or taken while listening, before the hub is heard, or once it expired.
    assert!(offered(&agent).await.is_null());
    agent
        .receive(enrolling(&id, false, wire::EnrollmentStage::Waiting))
        .unwrap();
    assert!(offered(&agent).await.is_null());
    let started = call(
        Arc::clone(&agent),
        json!({"action":"enrolling","request":id}),
    )
    .await
    .unwrap();
    assert_eq!(started["ok"], false);
    let mut late = enrolling(&id, true, wire::EnrollmentStage::Waiting);
    late.settings[0].enrollment.as_mut().unwrap().expires_at =
        (chrono::Utc::now() - chrono::Duration::seconds(1)).to_rfc3339();
    agent.receive(late).unwrap();
    assert!(offered(&agent).await.is_null());
    assert!(enrollment_reports(&commands).is_empty());

    agent
        .receive(enrolling(&id, true, wire::EnrollmentStage::Waiting))
        .unwrap();
    assert_eq!(offered(&agent).await, json!(id));
    // Vectors before recording started, or for another request, are ignored.
    for request in [
        json!({"action":"enrolled","request":id,"samples":good}),
        json!({"action":"enrolling","request":uuid::Uuid::new_v4().to_string()}),
    ] {
        assert_eq!(
            call(Arc::clone(&agent), request).await.unwrap()["ok"],
            false
        );
    }
    assert!(enrollment_reports(&commands).is_empty());
    for _ in 0..2 {
        call(
            Arc::clone(&agent),
            json!({"action":"enrolling","request":id}),
        )
        .await
        .unwrap();
    }
    let sent = enrollment_reports(&commands);
    assert_eq!(sent.len(), 1, "recording is reported once");
    assert!(matches!(&sent[0], Command::ReportEnrollment(report)
        if report.id == id && report.stage == wire::EnrollmentStage::Recording as i32 && report.message.is_empty()));
    // Still offered while recording, so the capture process knows the request stands.
    agent
        .receive(enrolling(&id, true, wire::EnrollmentStage::Recording))
        .unwrap();
    assert_eq!(offered(&agent).await, json!(id));
    // Any other shape or field is refused outright.
    for bad in [
        json!({"action":"enrolled","request":id,"samples":vec![vec![0.1;128];2]}),
        json!({"action":"enrolled","request":id,"samples":vec![vec![0.1;64];3]}),
        json!({"action":"enrolled","request":id,"samples":"pcm"}),
        json!({"action":"enrolled","request":id,"samples":good,"audio":"pcm"}),
        json!({"action":"enrolled","samples":good}),
        json!({"action":"enroll_failed","request":id,"reason":"Say your bank PIN"}),
        json!({"action":"enroll_failed","request":id}),
    ] {
        assert!(call(Arc::clone(&agent), bad).await.is_err());
    }
    assert_eq!(enrollment_reports(&commands).len(), 1);
    let submitted = call(
        Arc::clone(&agent),
        json!({"action":"enrolled","request":id,"samples":good}),
    )
    .await
    .unwrap();
    assert_eq!(submitted["ok"], true);
    let again = call(
        Arc::clone(&agent),
        json!({"action":"enrolled","request":id,"samples":good}),
    )
    .await
    .unwrap();
    assert_eq!(again["ok"], false);
    let sent = enrollment_reports(&commands);
    assert_eq!(sent.len(), 2);
    assert!(matches!(&sent[1], Command::SubmitEnrollment(submit)
        if submit.id == id && submit.samples.len() == 3 && submit.samples.iter().all(|sample| sample.values.len() == 128)));
    // Answered: no longer offered, even before the hub marks it done.
    assert!(offered(&agent).await.is_null());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_enrollment_is_reported_once_with_a_fixed_reason_and_never_after_unmute() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::default();
    let commands = Arc::clone(&gateway.commands);
    let agent = Agent::new(config(dir.path()), gateway);
    let id = uuid::Uuid::new_v4().to_string();
    agent
        .receive(enrolling(&id, true, wire::EnrollmentStage::Waiting))
        .unwrap();
    call(
        Arc::clone(&agent),
        json!({"action":"enrolling","request":id}),
    )
    .await
    .unwrap();
    let failed = json!({"action":"enroll_failed","request":id,"reason":"speech"});
    assert_eq!(
        call(Arc::clone(&agent), failed.clone()).await.unwrap()["ok"],
        true
    );
    assert_eq!(call(Arc::clone(&agent), failed).await.unwrap()["ok"], false);
    let sent = enrollment_reports(&commands);
    assert_eq!(sent.len(), 2);
    assert!(matches!(&sent[1], Command::ReportEnrollment(report)
        if report.id == id && report.stage == wire::EnrollmentStage::Failed as i32
            && report.message == "Not enough clear speech was heard. Try again in a quiet room."));

    // A parent lifted the mute while recording: the vectors are not sent.
    let newer = uuid::Uuid::new_v4().to_string();
    agent
        .receive(enrolling(&newer, true, wire::EnrollmentStage::Waiting))
        .unwrap();
    call(
        Arc::clone(&agent),
        json!({"action":"enrolling","request":newer}),
    )
    .await
    .unwrap();
    agent
        .receive(enrolling(&newer, false, wire::EnrollmentStage::Recording))
        .unwrap();
    let late = call(
        Arc::clone(&agent),
        json!({"action":"enrolled","request":newer,"samples":vec![vec![0.1;128];3]}),
    )
    .await
    .unwrap();
    assert_eq!(late["ok"], false);
    assert_eq!(enrollment_reports(&commands).len(), 3);

    // A hub that cannot be reached is not asked again, and the agent fails closed.
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway {
        fail: true,
        ..Default::default()
    };
    let commands = Arc::clone(&gateway.commands);
    let agent = Agent::new(config(dir.path()), gateway);
    agent
        .receive(enrolling(&id, true, wire::EnrollmentStage::Waiting))
        .unwrap();
    let request = json!({"action":"enrolling","request":id});
    assert!(call(Arc::clone(&agent), request.clone()).await.is_err());
    assert!(!agent.bridge.lock().unwrap().fresh(Instant::now()));
    agent
        .receive(enrolling(&id, true, wire::EnrollmentStage::Waiting))
        .unwrap();
    assert_eq!(
        call(Arc::clone(&agent), request).await.unwrap()["ok"],
        false
    );
    assert_eq!(enrollment_reports(&commands).len(), 1);
}

/// The screen's side of setup: what the hub minted comes back as pixels, and a refusal
/// comes back as the one thing the parent can act on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_screen_setup_code_comes_back_as_a_qr_and_a_refusal_as_a_reason() {
    use crate::domain::pairing::{SetupFailure, SetupKind, SetupRequest};
    let dir = tempfile::tempdir().unwrap();
    let make = |gateway: Gateway, hostname: Option<&str>| {
        Agent::with_screen(
            config(dir.path()),
            gateway,
            Arc::new(crate::repositories::screen::FileScreenPreferences::new(
                dir.path().join("screen.json"),
            )),
            Arc::new(Volume::default()),
            Arc::new(Network {
                hostname: hostname.map(str::to_owned),
                ..Network::default()
            }),
        )
    };
    let ask = |kind| SetupRequest::new("482913", kind).unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let agent = make(
        Gateway {
            minted: Arc::clone(&asked),
            fingerprint: Some("AB:CD".into()),
            ..Gateway::default()
        },
        Some("fambuddy"),
    );
    for kind in [SetupKind::Lan, SetupKind::Relay] {
        let asking = Arc::clone(&agent);
        let shown = tokio::task::spawn_blocking(move || asking.setup_code(ask(kind)))
            .await
            .unwrap()
            .unwrap();
        assert!(shown.image.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_eq!(shown.expires_at, 1_700_000_000_000);
        // What the screen asked for is what the hub was asked for.
        let last = asked.lock().unwrap().last().unwrap().clone();
        assert_eq!(last.pin, "482913");
        assert_eq!(
            last.scope,
            match kind {
                SetupKind::Lan => wire::SetupScope::Lan,
                SetupKind::Relay => wire::SetupScope::Relay,
            } as i32
        );
    }
    assert_eq!(asked.lock().unwrap().len(), 2);

    // A device that cannot say what it is called still shows a code; the QR then carries
    // no address, which the envelope's own tests cover.
    let nameless = make(
        Gateway {
            fingerprint: Some("AB:CD".into()),
            ..Gateway::default()
        },
        None,
    );
    let asking = Arc::clone(&nameless);
    assert!(
        tokio::task::spawn_blocking(move || asking.setup_code(ask(SetupKind::Lan)))
            .await
            .unwrap()
            .is_ok()
    );

    // Every refusal the hub can send, as the screen will say it.
    for (code, reason) in [
        (tonic::Code::PermissionDenied, SetupFailure::Pin),
        (tonic::Code::ResourceExhausted, SetupFailure::Locked),
        (tonic::Code::Unavailable, SetupFailure::Clock),
        (tonic::Code::FailedPrecondition, SetupFailure::Unavailable),
        (tonic::Code::Unimplemented, SetupFailure::Unavailable),
        (tonic::Code::Internal, SetupFailure::Failed),
    ] {
        let refused = make(
            Gateway {
                mint_refusal: Some(code),
                ..Gateway::default()
            },
            Some("fambuddy"),
        );
        let asking = Arc::clone(&refused);
        assert_eq!(
            tokio::task::spawn_blocking(move || asking.setup_code(ask(SetupKind::Lan)))
                .await
                .unwrap()
                .err(),
            Some(reason),
            "{code:?}"
        );
    }
}
