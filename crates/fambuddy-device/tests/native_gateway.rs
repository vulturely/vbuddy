#![cfg(all(feature = "linux", target_os = "linux"))]
use fambuddy::grpc::{
    self as wire,
    device_command_request::Command,
    fam_buddy_gateway_service_server::{FamBuddyGatewayService, FamBuddyGatewayServiceServer},
};
use fambuddy_device::{
    adapters::linux::gateway::{snapshot, Gateway},
    domain::configuration::Configuration,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tonic::{codegen::BoxStream, Request, Response, Status};
#[derive(Clone)]
struct Server {
    denied: Arc<AtomicBool>,
    missing: Arc<AtomicBool>,
}
fn output() -> wire::GatewayOutput {
    wire::GatewayOutput {
        settings: vec![wire::DeviceSettings {
            device: uuid::Uuid::new_v4().to_string(),
            wake_word: "hey buddy".into(),
            muted: true,
            camera_enabled: false,
            captions_enabled: true,
            screen_pin_set: false,
            ..Default::default()
        }],
        ..Default::default()
    }
}
#[tonic::async_trait]
impl FamBuddyGatewayService for Server {
    async fn enable_remote(
        &self,
        _: Request<wire::EnableRemoteRequest>,
    ) -> Result<Response<wire::EnableRemoteResponse>, Status> {
        Err(Status::unimplemented("Unsupported test RPC"))
    }
    async fn disable_remote(
        &self,
        _: Request<wire::DisableRemoteRequest>,
    ) -> Result<Response<wire::DisableRemoteResponse>, Status> {
        Err(Status::unimplemented("Unsupported test RPC"))
    }
    async fn pair_phone(
        &self,
        _: Request<wire::PairPhoneRequest>,
    ) -> Result<Response<wire::PairPhoneResponse>, Status> {
        Err(Status::unimplemented("Unsupported test RPC"))
    }
    async fn parent_command(
        &self,
        _: Request<wire::ParentCommandRequest>,
    ) -> Result<Response<wire::ParentCommandResponse>, Status> {
        Err(Status::unimplemented("Unsupported test RPC"))
    }
    /// Answers like the hub: a device bearer and a known scope, or a refusal whose code
    /// is the only thing the screen may learn.
    async fn mint_setup_code(
        &self,
        request: Request<wire::MintSetupCodeRequest>,
    ) -> Result<Response<wire::MintSetupCodeResponse>, Status> {
        if request
            .metadata()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            != Some("Bearer vrd_test")
        {
            return Err(Status::permission_denied("PRIVATE mint diagnostic"));
        }
        if self.denied.load(Ordering::Acquire) {
            return Err(Status::resource_exhausted("PRIVATE lockout diagnostic"));
        }
        let request = request.into_inner();
        if request.scope != wire::SetupScope::Lan as i32 {
            return Err(Status::failed_precondition("PRIVATE scope diagnostic"));
        }
        assert_eq!(request.pin, "482913");
        Ok(Response::new(wire::MintSetupCodeResponse {
            code: "vfp_minted".into(),
            expires_at_ms: 1_700_000_000_000,
            fingerprint: "AB:CD".into(),
        }))
    }
    async fn device_command(
        &self,
        request: Request<wire::DeviceCommandRequest>,
    ) -> Result<Response<wire::DeviceCommandResponse>, Status> {
        if self.denied.load(Ordering::Acquire)
            || request
                .metadata()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                != Some("Bearer vrd_test")
        {
            return Err(Status::permission_denied(
                "PRIVATE diagnostic must never escape",
            ));
        }
        assert!(matches!(
            request.into_inner().command,
            Some(Command::Voices(_) | Command::Submit(_) | Command::Complete(_))
        ));
        Ok(Response::new(wire::DeviceCommandResponse {
            output: (!self.missing.load(Ordering::Acquire)).then(output),
        }))
    }
    type WatchDeviceStream = BoxStream<wire::WatchDeviceResponse>;
    async fn watch_device(
        &self,
        request: Request<wire::WatchDeviceRequest>,
    ) -> Result<Response<Self::WatchDeviceStream>, Status> {
        if self.denied.load(Ordering::Acquire)
            || request
                .metadata()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                != Some("Bearer vrd_test")
        {
            return Err(Status::permission_denied("PRIVATE stream diagnostic"));
        }
        Ok(Response::new(Box::pin(tonic::codegen::tokio_stream::iter(
            [Ok(wire::WatchDeviceResponse {
                output: Some(output()),
            })],
        ))))
    }
    type WatchParentStream = BoxStream<wire::WatchParentResponse>;
    async fn watch_parent(
        &self,
        _: Request<wire::WatchParentRequest>,
    ) -> Result<Response<Self::WatchParentStream>, Status> {
        Err(Status::unimplemented("Unsupported test RPC"))
    }
    type SpeakDeviceStream = BoxStream<wire::SpeakDeviceResponse>;
    async fn speak_device(
        &self,
        request: Request<wire::SpeakDeviceRequest>,
    ) -> Result<Response<Self::SpeakDeviceStream>, Status> {
        if request
            .metadata()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            != Some("Bearer vrd_test")
        {
            return Err(Status::permission_denied("PRIVATE speech diagnostic"));
        }
        let pcm = match request.into_inner().speech {
            Some(wire::speak_device_request::Speech::Answer(answer)) => answer.text.into_bytes(),
            _ => return Err(Status::unavailable("No family voice")),
        };
        Ok(Response::new(Box::pin(tonic::codegen::tokio_stream::iter(
            [Ok(wire::SpeakDeviceResponse {
                pcm,
                sample_rate: 22_050,
            })],
        ))))
    }
    type OpenTalkStream = BoxStream<wire::OpenTalkResponse>;
    async fn open_talk(
        &self,
        _: Request<wire::OpenTalkRequest>,
    ) -> Result<Response<Self::OpenTalkStream>, Status> {
        Err(Status::unimplemented("Unsupported test RPC"))
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_tonic_tls_bearer_stream_and_fail_closed_errors() {
    let dir = tempfile::tempdir().unwrap();
    let cert = dir.path().join("cert.pem");
    let key = dir.path().join("key.pem");
    let generated = std::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
            "-addext",
            "basicConstraints=critical,CA:FALSE",
            "-keyout",
        ])
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .output()
        .unwrap();
    assert!(generated.status.success());
    let pem = std::fs::read(&cert).unwrap();
    let key = std::fs::read(key).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let denied = Arc::new(AtomicBool::new(false));
    let missing = Arc::new(AtomicBool::new(false));
    let service = Server {
        denied: Arc::clone(&denied),
        missing: Arc::clone(&missing),
    };
    let server = tokio::spawn(
        tonic::transport::Server::builder()
            .tls_config(
                tonic::transport::ServerTlsConfig::new()
                    .identity(tonic::transport::Identity::from_pem(pem.clone(), key)),
            )
            .unwrap()
            .add_service(FamBuddyGatewayServiceServer::new(service))
            .serve_with_incoming(
                tonic::codegen::tokio_stream::wrappers::TcpListenerStream::new(listener),
            ),
    );
    let config = Configuration {
        gateway: format!("https://{address}"),
        ..Configuration::default()
    };
    assert!(Gateway::connect(&config, "parent_wrong", pem.clone())
        .await
        .is_err());
    let gateway = Gateway::connect(&config, "vrd_test", pem).await.unwrap();
    assert_eq!(
        snapshot(
            gateway
                .command(Command::Voices(wire::NoArguments {}))
                .await
                .unwrap()
        )
        .settings
        .len(),
        1
    );
    // The family voice streams through the same authenticated TLS gateway.
    let mut speech = gateway
        .speak(wire::SpeakDeviceRequest {
            speech: Some(wire::speak_device_request::Speech::Answer(
                wire::SpokenAnswer {
                    turn: "turn".into(),
                    text: "hi".into(),
                },
            )),
        })
        .await
        .unwrap();
    assert_eq!(speech.message().await.unwrap().unwrap().pcm, b"hi");
    assert!(gateway
        .speak(wire::SpeakDeviceRequest {
            speech: Some(wire::speak_device_request::Speech::Cue(
                wire::SpokenCue::Paired.into()
            )),
        })
        .await
        .is_err());
    // The same stream through the gateway port the agent uses.
    use fambuddy_device::application::ports::runtime::gateway::GatewayPort;
    let mut ported = GatewayPort::speak(
        &gateway,
        wire::SpeakDeviceRequest {
            speech: Some(wire::speak_device_request::Speech::Answer(
                wire::SpokenAnswer {
                    turn: "turn".into(),
                    text: "port".into(),
                },
            )),
        },
    )
    .await
    .unwrap();
    use tonic::codegen::tokio_stream::StreamExt;
    assert_eq!(ported.next().await.unwrap().unwrap().pcm, b"port");
    let mut watch = gateway.watch().await.unwrap();
    assert!(watch.message().await.unwrap().unwrap().output.is_some());
    assert!(watch.message().await.unwrap().is_none());
    let agent_config = Configuration {
        voice_feedback: false,
        display_enabled: true,
        display_uid: Some(1001),
        capture_uid: 1002,
        ..config.clone()
    };
    let agent = fambuddy_device::application::services::bridge::linux::Agent::new(
        agent_config,
        gateway.clone(),
    );
    let speaker = uuid::Uuid::new_v4().to_string();
    let mut state = output();
    state.settings[0].muted = false;
    state.voices = vec![wire::Speaker {
        id: speaker.clone(),
        samples: vec![wire::SpeakerSample {
            values: vec![1.0; 128],
        }],
    }];
    agent.receive(state.clone()).unwrap();
    async fn capture(
        agent: Arc<fambuddy_device::application::services::bridge::linux::Agent>,
        value: serde_json::Value,
    ) -> fambuddy_device::Result<serde_json::Value> {
        tokio::task::spawn_blocking(move || agent.capture(value))
            .await
            .unwrap()
    }
    let settings = capture(Arc::clone(&agent), serde_json::json!({"action":"settings"}))
        .await
        .unwrap();
    assert_eq!(settings["authenticated"], true);
    assert_eq!(settings["muted"], false);
    assert_eq!(
        capture(Arc::clone(&agent), serde_json::json!({"action":"voices"}))
            .await
            .unwrap()["voices"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(capture(
        Arc::clone(&agent),
        serde_json::json!({"action":"wake","speaker":speaker,"text":"arbitrary"})
    )
    .await
    .is_err());
    assert_eq!(
        capture(
            Arc::clone(&agent),
            serde_json::json!({"action":"wake","speaker":"unknown"})
        )
        .await
        .unwrap()["listening"],
        false
    );
    assert_eq!(
        capture(
            Arc::clone(&agent),
            serde_json::json!({"action":"wake","speaker":speaker})
        )
        .await
        .unwrap()["listening"],
        true
    );
    capture(Arc::clone(&agent),serde_json::json!({"action":"submit","speaker":speaker,"turn":uuid::Uuid::new_v4().to_string(),"session":uuid::Uuid::new_v4().to_string(),"text":"accepted question"})).await.unwrap();
    assert_eq!(
        agent.display_snapshot().messages[0].text,
        "accepted question"
    );
    state.talk = Some("live".into());
    state.settings[0].camera_enabled = true;
    state.talk_offer = Some(wire::TalkDescription {
        session: "live".into(),
        video: false,
        ..Default::default()
    });
    agent.receive(state.clone()).unwrap();
    assert!(
        capture(Arc::clone(&agent), serde_json::json!({"action":"settings"}))
            .await
            .unwrap()["camera_session"]
            .is_null()
    );
    state.talk_offer.as_mut().unwrap().video = true;
    agent.receive(state).unwrap();
    assert_eq!(
        capture(Arc::clone(&agent), serde_json::json!({"action":"settings"}))
            .await
            .unwrap()["camera_session"],
        "live"
    );
    assert!(agent.display_snapshot().messages.is_empty());
    agent.fail_closed();
    assert_eq!(
        agent.display_snapshot().state,
        fambuddy_device::domain::display::DisplayState::Offline
    );
    assert!(
        capture(Arc::clone(&agent), serde_json::json!({"action":"voices"}))
            .await
            .unwrap()["voices"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    for denied_peer in [false, true] {
        let socket = dir.path().join(if denied_peer {
            "denied.sock"
        } else {
            "capture.sock"
        });
        let native_config = Configuration {
            socket: socket.clone(),
            capture_uid: unsafe { libc::getuid() } + u32::from(denied_peer),
            voice_feedback: false,
            webrtc: denied_peer,
            ..config.clone()
        };
        let native = fambuddy_device::application::services::bridge::linux::Agent::new(
            native_config,
            gateway.clone(),
        );
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let actor = tokio::spawn(fambuddy_device::adapters::linux::agent::run_until(
            native,
            Box::pin(async move {
                let _ = stopped.await;
            }),
        ));
        for _ in 0..50 {
            if socket.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let path = socket.clone();
        let response = tokio::task::spawn_blocking(move || {
            fambuddy_device::adapters::linux::ipc::request(
                &path,
                &serde_json::json!({"action":"settings"}),
            )
        })
        .await
        .unwrap();
        assert_eq!(response.is_err(), denied_peer);
        if !denied_peer {
            let path = socket.clone();
            assert!(tokio::task::spawn_blocking(move || {
                fambuddy_device::adapters::linux::ipc::request(
                    &path,
                    &serde_json::json!({"action":"settings","unexpected":true}),
                )
            })
            .await
            .unwrap()
            .is_err());
        }
        stop.send(()).unwrap();
        actor.await.unwrap().unwrap();
        assert!(!socket.exists());
    }
    let regular = dir.path().join("regular");
    std::fs::write(&regular, "preserve").unwrap();
    let native = fambuddy_device::application::services::bridge::linux::Agent::new(
        Configuration {
            socket: regular.clone(),
            voice_feedback: false,
            ..config.clone()
        },
        gateway.clone(),
    );
    assert!(fambuddy_device::adapters::linux::agent::run_until(
        native,
        Box::pin(std::future::ready(()))
    )
    .await
    .is_err());
    assert_eq!(std::fs::read_to_string(regular).unwrap(), "preserve");
    let native_config = config.clone();
    let native_ca = std::fs::read(&cert).unwrap();
    let native_dir = dir.path().to_path_buf();
    tokio::task::spawn_blocking(move || {
        use fambuddy_device::{
            adapters::linux::commands::NativeCommands,
            application::ports::commands::NativeCommandHost,
            application::services::startup::GatewayMaterial, domain::display::DisplayOptions,
        };
        let host = NativeCommands::new().unwrap();
        assert_eq!(
            host.gateway_status(
                &native_config,
                GatewayMaterial {
                    credential: "vrd_test".into(),
                    certificate: native_ca.clone()
                }
            )
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
            1
        );
        for enabled in [false, true] {
            let socket = native_dir.join(if enabled {
                "composition-enabled.sock"
            } else {
                "composition-disabled.sock"
            });
            std::fs::write(&socket, "preserve").unwrap();
            let config = Configuration {
                socket: socket.clone(),
                capture_uid: 1002,
                display_enabled: enabled,
                display_uid: Some(1001),
                display_socket: Some(native_dir.join("composition-display.sock")),
                ..native_config.clone()
            };
            let display = DisplayOptions {
                enabled,
                uid: Some(1001),
                socket: native_dir.join("composition-display.sock"),
            };
            assert!(host
                .agent(
                    config,
                    GatewayMaterial {
                        credential: "vrd_test".into(),
                        certificate: native_ca.clone()
                    },
                    display
                )
                .is_err());
            assert_eq!(std::fs::read_to_string(socket).unwrap(), "preserve");
        }
        assert!(host
            .capture(&Configuration {
                vosk_library: native_dir.join("missing-native-vosk.so"),
                ..native_config.clone()
            })
            .is_err());
        assert!(host.benchmark_voice(&native_dir, &native_dir).is_err());
        assert!(host
            .benchmark_recognition(&native_dir, &native_dir, &native_dir, &native_dir)
            .is_err());
    })
    .await
    .unwrap();
    missing.store(true, Ordering::Release);
    assert!(gateway
        .command(Command::Voices(wire::NoArguments {}))
        .await
        .unwrap_err()
        .to_string()
        .contains("Missing"));
    // The one RPC that carries a code of its own, over the same authenticated TLS.
    let ask = |scope: wire::SetupScope| wire::MintSetupCodeRequest {
        pin: "482913".into(),
        scope: scope as i32,
    };
    let minted = gateway
        .mint_setup_code(ask(wire::SetupScope::Lan))
        .await
        .unwrap();
    assert_eq!(minted.code, "vfp_minted");
    assert_eq!(minted.expires_at_ms, 1_700_000_000_000);
    assert_eq!(minted.fingerprint, "AB:CD");
    // And through the port the agent holds, which is what the screen actually calls.
    assert_eq!(
        GatewayPort::mint_setup_code(&gateway, ask(wire::SetupScope::Lan))
            .await
            .unwrap()
            .code,
        "vfp_minted"
    );
    // A refusal keeps its code, so the screen can say what to do about it, and loses the
    // hub's words, which are not written for a screen.
    use fambuddy_device::{adapters::linux::gateway::setup_refusal, domain::pairing::SetupFailure};
    let scoped = gateway
        .mint_setup_code(ask(wire::SetupScope::Relay))
        .await
        .unwrap_err();
    assert!(!scoped.to_string().contains("PRIVATE"));
    assert_eq!(setup_refusal(&scoped), SetupFailure::Unavailable);
    denied.store(true, Ordering::Release);
    let locked = gateway
        .mint_setup_code(ask(wire::SetupScope::Lan))
        .await
        .unwrap_err();
    assert!(!locked.to_string().contains("PRIVATE"));
    assert_eq!(setup_refusal(&locked), SetupFailure::Locked);
    let error = gateway
        .command(Command::Voices(wire::NoArguments {}))
        .await
        .unwrap_err()
        .to_string();
    assert!(!error.contains("PRIVATE"));
    assert!(gateway.watch().await.is_err());
    server.abort();
}

#[test]
fn update_settings_and_reports_map_every_contract_state() {
    use fambuddy_device::{
        adapters::linux::gateway::report,
        domain::update::{UpdateState, UpdateStatus},
    };
    for (state, contract) in [
        (UpdateState::Unknown, wire::UpdateState::Unspecified),
        (UpdateState::Current, wire::UpdateState::Current),
        (UpdateState::Available, wire::UpdateState::Available),
        (UpdateState::Installing, wire::UpdateState::Installing),
        (UpdateState::Failed, wire::UpdateState::Failed),
    ] {
        let sent = report(UpdateStatus {
            installed: "v0.1.1".into(),
            available: "v0.1.2".into(),
            state,
        });
        assert_eq!(sent.state, contract as i32);
        assert_eq!(
            (sent.installed.as_str(), sent.available.as_str()),
            ("v0.1.1", "v0.1.2")
        );
        let mut output = output();
        let settings = &mut output.settings[0];
        settings.auto_update = true;
        settings.update_requested = true;
        settings.installed_version = "v0.1.1".into();
        settings.available_version = "v0.1.2".into();
        settings.update_state = contract as i32;
        let updates = snapshot(output).settings.remove(0).updates;
        assert!(updates.automatic && updates.requested);
        assert_eq!(updates.reported.state, state);
        assert_eq!(updates.reported.available, "v0.1.2");
    }
    let mut output = output();
    output.settings[0].update_state = 99;
    assert_eq!(
        snapshot(output).settings[0].updates.reported.state,
        UpdateState::Unknown
    );
}
