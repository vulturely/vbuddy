//! Exercise actual protobuf framing and transport, not application-method mocks.
use super::{fixture, Fixture};
use crate::{
    api,
    grpc::{self as wire, fam_buddy_gateway_service_client::FamBuddyGatewayServiceClient},
};
use prost::Message;
use std::sync::atomic::Ordering;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{
    transport::{
        Certificate, Channel, ClientTlsConfig, Endpoint, Identity, Server, ServerTlsConfig,
    },
    Request,
};

struct RunningServer {
    port: u16,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for RunningServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn serve(fixture: &Fixture, tls: Option<Identity>) -> RunningServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut server = Server::builder().accept_http1(true);
    if let Some(identity) = tls {
        server = server
            .tls_config(ServerTlsConfig::new().identity(identity))
            .unwrap();
    }
    let router = api::router(fixture.hub.clone(), None);
    let task = tokio::spawn(async move {
        server
            .add_routes(router.into())
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    RunningServer { port, task }
}
fn authenticated<T>(body: T, token: &str) -> Request<T> {
    let mut request = Request::new(body);
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    request
}
async fn device(
    client: &mut FamBuddyGatewayServiceClient<Channel>,
    f: &Fixture,
    command: wire::device_command_request::Command,
) -> wire::GatewayOutput {
    client
        .device_command(authenticated(
            wire::DeviceCommandRequest {
                command: Some(command),
            },
            &f.token,
        ))
        .await
        .unwrap()
        .into_inner()
        .output
        .unwrap()
}
async fn parent(
    client: &mut FamBuddyGatewayServiceClient<Channel>,
    f: &Fixture,
    command: wire::parent_command_request::Command,
) -> wire::GatewayOutput {
    client
        .parent_command(authenticated(
            wire::ParentCommandRequest {
                command: Some(command),
            },
            &f.parent,
        ))
        .await
        .unwrap()
        .into_inner()
        .output
        .unwrap()
}

#[tokio::test]
async fn native_grpc_preserves_both_approval_gates_and_rejects_invalid_commands() {
    use wire::{
        device_command_request::Command as Device, parent_command_request::Command as Parent,
    };
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    let error = client
        .parent_command(wire::ParentCommandRequest::default())
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unauthenticated);
    let error = client
        .parent_command(authenticated(
            wire::ParentCommandRequest::default(),
            &f.parent,
        ))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    let error = client
        .device_command(authenticated(
            wire::DeviceCommandRequest {
                command: Some(Device::Poll(wire::NoArguments {})),
            },
            &f.parent,
        ))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::PermissionDenied);
    let invalid_review = wire::ParentCommandRequest {
        command: Some(Parent::Approve(wire::ApproveTurn {
            device: f.device.to_string(),
            turn: uuid::Uuid::new_v4().to_string(),
            review: vec![1],
        })),
    };
    let error = client
        .parent_command(authenticated(invalid_review, &f.parent))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    let oversized = wire::DeviceCommandRequest {
        command: Some(Device::Submit(wire::SubmitQuestion {
            speaker: f.speaker.to_string(),
            turn: uuid::Uuid::new_v4().to_string(),
            session: uuid::Uuid::new_v4().to_string(),
            text: "x".repeat(20_000),
            reading: None,
        })),
    };
    assert!(client
        .device_command(authenticated(oversized, &f.token))
        .await
        .is_err());
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
    let turn = uuid::Uuid::new_v4().to_string();
    device(
        &mut client,
        &f,
        Device::Submit(wire::SubmitQuestion {
            speaker: f.speaker.to_string(),
            turn: turn.clone(),
            session: uuid::Uuid::new_v4().to_string(),
            text: "Why is the sky blue?".into(),
            reading: None,
        }),
    )
    .await;
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
    assert!(device(&mut client, &f, Device::Poll(wire::NoArguments {}))
        .await
        .playback
        .is_none());
    let list = parent(
        &mut client,
        &f,
        Parent::List(wire::ListDevices {
            family: f.family.to_string(),
        }),
    )
    .await;
    let question = &list.turns[0];
    let answer = parent(
        &mut client,
        &f,
        Parent::Approve(wire::ApproveTurn {
            device: f.device.to_string(),
            turn: turn.clone(),
            review: question.review.clone().unwrap(),
        }),
    )
    .await;
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 1);
    assert!(device(&mut client, &f, Device::Poll(wire::NoArguments {}))
        .await
        .playback
        .is_none());
    parent(
        &mut client,
        &f,
        Parent::Approve(wire::ApproveTurn {
            device: f.device.to_string(),
            turn,
            review: answer.turns[0].review.clone().unwrap(),
        }),
    )
    .await;
    assert_eq!(
        device(&mut client, &f, Device::Poll(wire::NoArguments {}))
            .await
            .playback
            .unwrap()
            .text,
        "Sunlight scatters in the air."
    );
    assert!(device(&mut client, &f, Device::Poll(wire::NoArguments {}))
        .await
        .playback
        .is_none());
}

#[tokio::test]
async fn grpc_web_returns_binary_protobuf_on_the_same_service() {
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    let f = fixture().await;
    let request = wire::ParentCommandRequest {
        command: Some(wire::parent_command_request::Command::List(
            wire::ListDevices {
                family: f.family.to_string(),
            },
        )),
    }
    .encode_to_vec();
    let mut frame = vec![0];
    frame.extend_from_slice(&(request.len() as u32).to_be_bytes());
    frame.extend(request);
    let response = api::router(f.hub.clone(), None)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/rpc/vulture.fambuddy.v1.FamBuddyGatewayService/ParentCommand")
                .header("content-type", "application/grpc-web+proto")
                .header("authorization", format!("Bearer {}", f.parent))
                .body(Body::from(frame))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("application/grpc-web"));
    let body = to_bytes(response.into_body(), 262144).await.unwrap();
    assert_eq!(body[0], 0);
    let size = u32::from_be_bytes(body[1..5].try_into().unwrap()) as usize;
    let decoded = wire::ParentCommandResponse::decode(&body[5..5 + size]).unwrap();
    assert_eq!(
        decoded.output.unwrap().settings[0].device,
        f.device.to_string()
    );
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn native_client_checks_tls_identity_and_device_authorization() {
    let f = fixture().await;
    let cert = f.dir.path().join("server.crt");
    let key = f.dir.path().join("server.key");
    let status = std::process::Command::new("openssl")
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
            "subjectAltName=DNS:localhost,IP:127.0.0.1",
            "-addext",
            "basicConstraints=critical,CA:FALSE",
            "-keyout",
        ])
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let identity = Identity::from_pem(std::fs::read(&cert).unwrap(), std::fs::read(&key).unwrap());
    let running = serve(&f, Some(identity)).await;
    let address = format!("https://127.0.0.1:{}", running.port);
    let certificate = Certificate::from_pem(std::fs::read(&cert).unwrap());
    let wrong_name = Endpoint::from_shared(address.clone())
        .unwrap()
        .tls_config(
            ClientTlsConfig::new()
                .ca_certificate(certificate.clone())
                .domain_name("untrusted.invalid"),
        )
        .unwrap();
    assert!(wrong_name.connect().await.is_err());
    let untrusted = Endpoint::from_shared(address.clone())
        .unwrap()
        .tls_config(ClientTlsConfig::new().domain_name("localhost"))
        .unwrap();
    assert!(untrusted.connect().await.is_err());
    let channel = Endpoint::from_shared(address)
        .unwrap()
        .tls_config(
            ClientTlsConfig::new()
                .ca_certificate(certificate)
                .domain_name("localhost"),
        )
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut client = FamBuddyGatewayServiceClient::new(channel);
    let poll = || wire::DeviceCommandRequest {
        command: Some(wire::device_command_request::Command::Poll(
            wire::NoArguments {},
        )),
    };
    assert_eq!(
        client.device_command(poll()).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(
        client
            .device_command(authenticated(poll(), "invalid"))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::PermissionDenied
    );
    assert!(device(
        &mut client,
        &f,
        wire::device_command_request::Command::Poll(wire::NoArguments {})
    )
    .await
    .playback
    .is_none());
    device(
        &mut client,
        &f,
        wire::device_command_request::Command::Submit(wire::SubmitQuestion {
            speaker: f.speaker.to_string(),
            turn: uuid::Uuid::new_v4().to_string(),
            session: uuid::Uuid::new_v4().to_string(),
            text: "Why is the sky blue?".into(),
            reading: None,
        }),
    )
    .await;
    // An empty speaker is a voice the device could not tell apart: still a question.
    device(
        &mut client,
        &f,
        wire::device_command_request::Command::Submit(wire::SubmitQuestion {
            speaker: String::new(),
            turn: uuid::Uuid::new_v4().to_string(),
            session: uuid::Uuid::new_v4().to_string(),
            text: "What is a rainbow?".into(),
            reading: None,
        }),
    )
    .await;
    assert!(device(
        &mut client,
        &f,
        wire::device_command_request::Command::Poll(wire::NoArguments {})
    )
    .await
    .playback
    .is_none());
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn parent_stream_pushes_new_questions_without_polling_and_rejects_other_households() {
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    assert!(client
        .watch_parent(wire::WatchParentRequest {
            family: f.family.to_string()
        })
        .await
        .is_err());
    assert!(client
        .watch_parent(authenticated(
            wire::WatchParentRequest {
                family: uuid::Uuid::new_v4().to_string()
            },
            &f.parent
        ))
        .await
        .is_err());
    let mut stream = client
        .watch_parent(authenticated(
            wire::WatchParentRequest {
                family: f.family.to_string(),
            },
            &f.parent,
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(stream
        .message()
        .await
        .unwrap()
        .unwrap()
        .output
        .unwrap()
        .turns
        .is_empty());
    super::submit(&f).await;
    let update = tokio::time::timeout(std::time::Duration::from_secs(1), stream.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .output
        .unwrap();
    assert_eq!(update.turns.len(), 1);
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
    f.hub
        .parent(&f.parent, crate::protocol::ParentCommand::Logout {})
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(1), stream.message())
            .await
            .unwrap()
            .is_err()
    );
}

#[tokio::test]
async fn webrtc_signaling_binds_device_session_and_stops_on_mute() {
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    let offer = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
    assert!(client
        .open_talk(authenticated(
            wire::OpenTalkRequest {
                video: false,
                ice_servers: vec![],
                device: f.device.to_string(),
                offer: "v=0\r\nm=video 9 RTP/AVP 96".into()
            },
            &f.parent
        ))
        .await
        .is_err());
    let mut stream = client
        .open_talk(authenticated(
            wire::OpenTalkRequest {
                video: false,
                ice_servers: vec![],
                device: f.device.to_string(),
                offer: offer.into(),
            },
            &f.parent,
        ))
        .await
        .unwrap()
        .into_inner();
    let opened = stream.message().await.unwrap().unwrap();
    let session = uuid::Uuid::parse_str(&opened.session).unwrap();
    let output = f
        .hub
        .device(&f.token, crate::protocol::DeviceCommand::Poll {})
        .await
        .unwrap();
    assert_eq!(output.talk_offer.unwrap().sdp, offer);
    assert!(f
        .hub
        .device(
            &f.token,
            crate::protocol::DeviceCommand::TalkAnswer {
                session: uuid::Uuid::new_v4(),
                sdp: offer.into()
            }
        )
        .await
        .is_err());
    f.hub
        .device(
            &f.token,
            crate::protocol::DeviceCommand::TalkAnswer {
                session,
                sdp: offer.into(),
            },
        )
        .await
        .unwrap();
    let answer = tokio::time::timeout(std::time::Duration::from_secs(1), stream.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(answer.answer.as_deref(), Some(offer));
    f.hub
        .parent(
            &f.parent,
            crate::protocol::ParentCommand::Configure {
                device: f.device,
                wake_word: "hey buddy".into(),
                muted: true,
            },
        )
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(1), stream.message())
            .await
            .unwrap()
            .is_err()
    );
    assert!(f
        .hub
        .device(&f.token, crate::protocol::DeviceCommand::Poll {})
        .await
        .unwrap()
        .talk_offer
        .is_none());
}

#[tokio::test]
async fn configured_vulture_origin_can_pair_over_grpc_web() {
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    let f = fixture().await;
    let mut store = crate::storage::Store::open(&f.dir.path().join("home.db"), &[7; 32]).unwrap();
    let code = store.phone_code().unwrap();
    let origin = "https://vulture.example";
    let router = api::app_origins(api::router(f.hub.clone(), None), origin).unwrap();
    let path = "/rpc/vulture.fambuddy.v1.FamBuddyGatewayService/PairPhone";
    for (source, allowed) in [(origin, true), ("https://attacker.example", false)] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("OPTIONS")
                    .uri(path)
                    .header("origin", source)
                    .header("access-control-request-method", "POST")
                    .header("access-control-request-headers", "content-type,x-grpc-web")
                    .header("access-control-request-private-network", "true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response
                .headers()
                .get("access-control-allow-origin")
                .is_some_and(|value| value == source),
            allowed
        );
    }
    let payload = wire::PairPhoneRequest { code }.encode_to_vec();
    let mut frame = vec![0];
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend(payload);
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(path)
                .header("origin", origin)
                .header("content-type", "application/grpc-web+proto")
                .header("x-grpc-web", "1")
                .body(Body::from(frame))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()["access-control-allow-origin"], origin);
    let body = to_bytes(response.into_body(), 262144).await.unwrap();
    assert_eq!(body[0], 0);
    let size = u32::from_be_bytes(body[1..5].try_into().unwrap()) as usize;
    let paired = wire::PairPhoneResponse::decode(&body[5..5 + size]).unwrap();
    assert_eq!(paired.family, f.family.to_string());
    assert!(!paired.token.is_empty());
}

#[tokio::test]
async fn parents_ask_switch_captions_and_watch_live_captions_over_grpc() {
    use wire::{
        device_command_request::Command as Device, parent_command_request::Command as Parent,
    };
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    for command in [
        Parent::Ask(wire::AskBuddy {
            device: "not-a-device".into(),
            text: "Why is the sky blue?".into(),
        }),
        Parent::ConfigureCaptions(wire::ConfigureCaptions {
            device: uuid::Uuid::nil().to_string(),
            enabled: false,
        }),
    ] {
        let error = client
            .parent_command(authenticated(
                wire::ParentCommandRequest {
                    command: Some(command),
                },
                &f.parent,
            ))
            .await
            .unwrap_err();
        assert_eq!(error.code(), tonic::Code::InvalidArgument);
    }
    let asked = parent(
        &mut client,
        &f,
        Parent::Ask(wire::AskBuddy {
            device: f.device.to_string(),
            text: "Why is the sky blue?".into(),
        }),
    )
    .await;
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 1);
    let review = &asked.turns[0];
    assert_eq!(review.stage, wire::TurnStage::AnswerPending as i32);
    let turn = review.scope.as_ref().unwrap().turn.clone();
    parent(
        &mut client,
        &f,
        Parent::Approve(wire::ApproveTurn {
            device: f.device.to_string(),
            turn: turn.clone(),
            review: review.review.clone().unwrap(),
        }),
    )
    .await;
    let mut stream = client
        .watch_parent(authenticated(
            wire::WatchParentRequest {
                family: f.family.to_string(),
            },
            &f.parent,
        ))
        .await
        .unwrap()
        .into_inner();
    let initial = stream.message().await.unwrap().unwrap().output.unwrap();
    assert!(initial.captions.is_empty());
    assert!(initial.settings[0].captions_enabled);
    // The device claiming playback is pushed to watching parents at once.
    device(&mut client, &f, Device::Poll(wire::NoArguments {})).await;
    let speaking = next(&mut stream).await;
    let caption = &speaking.captions[0];
    assert_eq!(caption.device, f.device.to_string());
    assert_eq!(caption.turn, turn);
    assert_eq!(caption.text, "Sunlight scatters in the air.");
    chrono::DateTime::parse_from_rfc3339(&caption.started_at).unwrap();
    let off = parent(
        &mut client,
        &f,
        Parent::ConfigureCaptions(wire::ConfigureCaptions {
            device: f.device.to_string(),
            enabled: false,
        }),
    )
    .await;
    assert!(!off.settings[0].captions_enabled);
    assert!(off.captions.is_empty());
    let hidden = next(&mut stream).await;
    assert!(hidden.captions.is_empty());
    assert!(!hidden.settings[0].captions_enabled);
    assert!(
        !device(&mut client, &f, Device::Poll(wire::NoArguments {}))
            .await
            .settings[0]
            .captions_enabled
    );
}
async fn next(stream: &mut tonic::Streaming<wire::WatchParentResponse>) -> wire::GatewayOutput {
    tokio::time::timeout(std::time::Duration::from_secs(1), stream.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .output
        .unwrap()
}

async fn check_pin(
    client: &mut FamBuddyGatewayServiceClient<Channel>,
    f: &Fixture,
    pin: &str,
) -> Result<wire::GatewayOutput, (tonic::Code, String)> {
    use wire::device_command_request::Command as Device;
    let response = client
        .device_command(authenticated(
            wire::DeviceCommandRequest {
                command: Some(Device::VerifyScreenPin(wire::ScreenPin { pin: pin.into() })),
            },
            &f.token,
        ))
        .await
        .map_err(|status| (status.code(), status.message().to_owned()))?;
    Ok(response.into_inner().output.unwrap())
}

#[tokio::test]
async fn screen_pins_are_set_by_parents_and_checked_by_devices_over_grpc() {
    use wire::parent_command_request::Command as Parent;
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    let configure = |device: String, pin: &str| {
        Parent::ConfigureScreenPin(wire::ConfigureScreenPin {
            device,
            pin: pin.into(),
        })
    };
    let unset = check_pin(&mut client, &f, "1234").await.unwrap_err();
    assert_eq!(unset.0, tonic::Code::PermissionDenied);
    assert!(unset.1.contains("parent"));
    for (device, pin, code) in [
        (
            "not-a-device".to_string(),
            "1234",
            tonic::Code::InvalidArgument,
        ),
        (f.device.to_string(), "12", tonic::Code::FailedPrecondition),
    ] {
        let error = client
            .parent_command(authenticated(
                wire::ParentCommandRequest {
                    command: Some(configure(device, pin)),
                },
                &f.parent,
            ))
            .await
            .unwrap_err();
        assert_eq!(error.code(), code);
    }
    let set = parent(&mut client, &f, configure(f.device.to_string(), "1234")).await;
    assert!(set.settings[0].screen_pin_set);
    let ok = check_pin(&mut client, &f, "1234").await.unwrap();
    assert!(ok.settings[0].screen_pin_set);
    for _ in 1..5 {
        let wrong = check_pin(&mut client, &f, "4321").await.unwrap_err();
        assert_eq!(wrong.0, tonic::Code::PermissionDenied);
    }
    for pin in ["4321", "1234"] {
        let locked = check_pin(&mut client, &f, pin).await.unwrap_err();
        assert_eq!(locked.0, tonic::Code::ResourceExhausted);
    }
    let cleared = parent(&mut client, &f, configure(f.device.to_string(), "")).await;
    assert!(!cleared.settings[0].screen_pin_set);
}

#[tokio::test]
async fn a_device_mints_a_setup_code_over_grpc_and_nothing_else_may() {
    use wire::parent_command_request::Command as Parent;
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    parent(
        &mut client,
        &f,
        Parent::ConfigureScreenPin(wire::ConfigureScreenPin {
            device: f.device.to_string(),
            pin: "1234".into(),
        }),
    )
    .await;
    let body = |pin: &str, scope: wire::SetupScope| wire::MintSetupCodeRequest {
        pin: pin.into(),
        scope: scope as i32,
    };
    // Unlike PairPhone, this RPC is not the unauthenticated endpoint.
    let anonymous = client
        .mint_setup_code(Request::new(body("1234", wire::SetupScope::Lan)))
        .await
        .unwrap_err();
    assert_eq!(anonymous.code(), tonic::Code::Unauthenticated);
    for (token, pin, scope, expected) in [
        // A parent credential is not a device credential, PIN or no PIN.
        (
            &f.parent,
            "1234",
            wire::SetupScope::Lan,
            tonic::Code::PermissionDenied,
        ),
        // An unset scope is refused rather than defaulted to either side of the
        // boundary.
        (
            &f.token,
            "1234",
            wire::SetupScope::Unspecified,
            tonic::Code::InvalidArgument,
        ),
        (
            &f.token,
            "0000",
            wire::SetupScope::Lan,
            tonic::Code::PermissionDenied,
        ),
    ] {
        let error = client
            .mint_setup_code(authenticated(body(pin, scope), token))
            .await
            .unwrap_err();
        assert_eq!(error.code(), expected, "{pin} {scope:?}");
    }
    let minted = client
        .mint_setup_code(authenticated(body("1234", wire::SetupScope::Lan), &f.token))
        .await
        .unwrap()
        .into_inner();
    assert!(minted.code.starts_with("vfp_"));
    assert!(minted.expires_at_ms > chrono::Utc::now().timestamp_millis());
    // This server was built without TLS, so there is no certificate to name. A served
    // one is carried instead, which `tests::certificate` covers.
    assert!(minted.fingerprint.is_empty());
    // What was minted at the screen pairs a parent exactly as a printed code does.
    let paired = client
        .pair_phone(Request::new(wire::PairPhoneRequest { code: minted.code }))
        .await
        .unwrap()
        .into_inner();
    assert!(!paired.token.is_empty());
}

#[tokio::test]
async fn updates_are_switched_requested_and_reported_over_grpc() {
    use wire::{
        device_command_request::Command as Device, parent_command_request::Command as Parent,
    };
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    let on = parent(
        &mut client,
        &f,
        Parent::ConfigureUpdates(wire::ConfigureUpdates {
            device: f.device.to_string(),
            automatic: true,
        }),
    )
    .await;
    assert!(on.settings[0].auto_update);
    assert!(!on.settings[0].update_requested);
    let install = || wire::ParentCommandRequest {
        command: Some(Parent::InstallUpdate(wire::DeviceTarget {
            device: f.device.to_string(),
        })),
    };
    let nothing = client
        .parent_command(authenticated(install(), &f.parent))
        .await
        .unwrap_err();
    assert_eq!(nothing.code(), tonic::Code::FailedPrecondition);
    let versions = |installed: &str, state: wire::UpdateState| wire::DeviceCommandRequest {
        command: Some(Device::ReportVersions(wire::ReportVersions {
            installed: installed.into(),
            available: "v0.1.9".into(),
            state: state as i32,
        })),
    };
    let bad = client
        .device_command(authenticated(
            versions("0.1.8", wire::UpdateState::Available),
            &f.token,
        ))
        .await
        .unwrap_err();
    assert_eq!(bad.code(), tonic::Code::FailedPrecondition);
    let reported = client
        .device_command(authenticated(
            versions("v0.1.8", wire::UpdateState::Available),
            &f.token,
        ))
        .await
        .unwrap()
        .into_inner()
        .output
        .unwrap();
    let settings = &reported.settings[0];
    assert_eq!(settings.installed_version, "v0.1.8");
    assert_eq!(settings.available_version, "v0.1.9");
    assert_eq!(settings.update_state, wire::UpdateState::Available as i32);
    let asked = client
        .parent_command(authenticated(install(), &f.parent))
        .await
        .unwrap()
        .into_inner()
        .output
        .unwrap();
    assert!(asked.settings[0].update_requested);
    let installing = client
        .device_command(authenticated(
            versions("v0.1.8", wire::UpdateState::Installing),
            &f.token,
        ))
        .await
        .unwrap()
        .into_inner()
        .output
        .unwrap();
    assert!(!installing.settings[0].update_requested);
    assert_eq!(
        installing.settings[0].update_state,
        wire::UpdateState::Installing as i32
    );
}

#[tokio::test]
async fn voice_labels_origins_and_revisions_cross_grpc() {
    use wire::{
        device_command_request::Command as Device, parent_command_request::Command as Parent,
    };
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    let labelled = parent(
        &mut client,
        &f,
        Parent::LabelVoice(wire::LabelVoice {
            device: f.device.to_string(),
            speaker: f.child.to_string(),
            name: "Maya".into(),
            role: wire::AskerRole::Child as i32,
        }),
    )
    .await;
    assert!(labelled.voice_labels.contains(&wire::VoiceLabel {
        speaker: f.child.to_string(),
        name: "Maya".into(),
        role: wire::AskerRole::Child as i32,
    }));
    let submitted = device(
        &mut client,
        &f,
        Device::Submit(wire::SubmitQuestion {
            speaker: f.child.to_string(),
            turn: uuid::Uuid::new_v4().to_string(),
            session: uuid::Uuid::new_v4().to_string(),
            text: "Why is the sky blue?".into(),
            reading: None,
        }),
    )
    .await;
    assert!(submitted.voice_labels.is_empty());
    let listed = parent(
        &mut client,
        &f,
        Parent::List(wire::ListDevices {
            family: f.family.to_string(),
        }),
    )
    .await;
    let review = &listed.turns[0];
    assert_eq!(
        review.origin,
        Some(wire::TurnOrigin {
            name: "Maya".into(),
            role: wire::AskerRole::Child as i32,
            channel: "voice".into(),
        })
    );
    assert_eq!(review.answered_by, wire::AnswerSource::Unspecified as i32);
    let turn = review.scope.as_ref().unwrap().turn.clone();
    // A question cannot be revised before it has an answer.
    let early = client
        .parent_command(authenticated(
            wire::ParentCommandRequest {
                command: Some(Parent::Revise(wire::ReviseTurn {
                    device: f.device.to_string(),
                    turn: turn.clone(),
                    instruction: "Shorter.".into(),
                })),
            },
            &f.parent,
        ))
        .await
        .unwrap_err();
    assert_eq!(early.code(), tonic::Code::FailedPrecondition);
    // A child's question: this hub has no on-device AI, so it waits for a parent after the
    // FamBuddy's fixed reply, and never reaches the provider on its own.
    let waiting = parent(
        &mut client,
        &f,
        Parent::Approve(wire::ApproveTurn {
            device: f.device.to_string(),
            turn: turn.clone(),
            review: review.review.clone().unwrap(),
        }),
    )
    .await;
    let question = waiting
        .turns
        .iter()
        .find(|view| view.scope.as_ref().unwrap().turn == turn)
        .unwrap();
    assert_eq!(question.stage, wire::TurnStage::NeedsParent as i32);
    assert_eq!(question.text, "Why is the sky blue?");
    assert!(question.review.is_none());
    // The fixed reply is approved by the hub itself and waits only to be spoken.
    assert!(waiting
        .turns
        .iter()
        .any(|view| view.destination == "FamBuddy's fixed reply"
            && view.stage == wire::TurnStage::AnswerApproved as i32
            && view.answered_by == wire::AnswerSource::Local as i32));
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 0);
    assert!(!waiting.settings[0].local_ai);
    assert_eq!(waiting.settings[0].ai_mode, wire::AiMode::LocalFirst as i32);
    // The parent chooses the cloud for it.
    let answered = parent(
        &mut client,
        &f,
        Parent::AskCloud(wire::AskCloud {
            device: f.device.to_string(),
            turn: turn.clone(),
        }),
    )
    .await;
    let answer = answered
        .turns
        .iter()
        .find(|view| view.scope.as_ref().unwrap().turn == turn)
        .unwrap();
    assert_eq!(answer.stage, wire::TurnStage::AnswerPending as i32);
    assert_eq!(answer.answered_by, wire::AnswerSource::Cloud as i32);
    assert_eq!(f.provider.0.load(Ordering::SeqCst), 1);
    let mode = parent(
        &mut client,
        &f,
        Parent::ConfigureAiMode(wire::ConfigureAiMode {
            device: f.device.to_string(),
            mode: wire::AiMode::CloudOnly as i32,
        }),
    )
    .await;
    assert_eq!(mode.settings[0].ai_mode, wire::AiMode::CloudOnly as i32);
}

#[tokio::test]
async fn licenses_are_installed_and_reported_over_grpc_without_the_token() {
    use crate::domain::license::{testing, REMOTE_ACCESS};
    use wire::parent_command_request::Command as Parent;
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    let token = testing::token(&[REMOTE_ACCESS]);
    let install = |token: &str| wire::ParentCommandRequest {
        command: Some(Parent::InstallLicense(wire::InstallLicense {
            device: f.device.to_string(),
            token: token.into(),
        })),
    };
    let installed = client
        .parent_command(authenticated(install(&token), &f.parent))
        .await
        .unwrap()
        .into_inner()
        .output
        .unwrap();
    let status = installed.settings[0].license.clone().unwrap();
    assert_eq!(status.state, wire::LicenseState::Valid as i32);
    assert_eq!(status.edition, "family");
    assert_eq!(status.features, [REMOTE_ACCESS]);
    assert!(chrono::DateTime::parse_from_rfc3339(&status.expires_at).is_ok());
    assert!(!format!("{installed:?}").contains(&token));
    let refused = client
        .parent_command(authenticated(install("not-a-license"), &f.parent))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition);
    assert!(refused.message().contains("not a valid FamBuddy license"));
    let camera = client
        .parent_command(authenticated(
            wire::ParentCommandRequest {
                command: Some(Parent::ConfigureCamera(wire::ConfigureCamera {
                    device: f.device.to_string(),
                    enabled: true,
                })),
            },
            &f.parent,
        ))
        .await
        .unwrap_err();
    assert_eq!(camera.code(), tonic::Code::FailedPrecondition);
    assert_eq!(
        camera.message(),
        "This needs a FamBuddy license with Live camera."
    );
    let removed = parent(
        &mut client,
        &f,
        Parent::InstallLicense(wire::InstallLicense {
            device: f.device.to_string(),
            token: String::new(),
        }),
    )
    .await;
    let status = removed.settings[0].license.clone().unwrap();
    assert_eq!(status.state, wire::LicenseState::None as i32);
    assert!(status.features.is_empty());
    assert!(status.expires_at.is_empty());
}

#[test]
fn a_reading_from_the_camera_is_its_own_device_command() {
    use crate::{domain::actions::ReadingTask, protocol::DeviceCommand};
    let request = |task: wire::ReadingTask| wire::DeviceCommandRequest {
        command: Some(wire::device_command_request::Command::Submit(
            wire::SubmitQuestion {
                speaker: uuid::Uuid::new_v4().to_string(),
                turn: uuid::Uuid::new_v4().to_string(),
                session: uuid::Uuid::new_v4().to_string(),
                text: "read this".into(),
                reading: Some(wire::CameraReading {
                    task: task as i32,
                    text: "The cat sat.".into(),
                }),
            },
        )),
    };
    for (task, expected) in [
        (wire::ReadingTask::ReadOut, ReadingTask::ReadOut),
        (wire::ReadingTask::Help, ReadingTask::Help),
    ] {
        match DeviceCommand::try_from(request(task)) {
            Ok(DeviceCommand::Read {
                task, page, text, ..
            }) => {
                assert_eq!(task, expected);
                assert_eq!(page, "The cat sat.");
                assert_eq!(text, "read this");
            }
            _ => panic!("not a reading"),
        }
    }
    assert_eq!(
        DeviceCommand::try_from(request(wire::ReadingTask::Unspecified))
            .err()
            .unwrap()
            .code(),
        tonic::Code::InvalidArgument
    );
}

#[tokio::test]
async fn native_grpc_names_a_buddy_and_reports_its_role() {
    use wire::parent_command_request::Command as Parent;
    let f = fixture().await;
    let running = serve(&f, None).await;
    let mut client =
        FamBuddyGatewayServiceClient::connect(format!("http://127.0.0.1:{}", running.port))
            .await
            .unwrap();
    let rename = |name: &str| {
        Parent::Rename(wire::RenameBuddy {
            device: f.device.to_string(),
            name: name.into(),
        })
    };
    parent(&mut client, &f, rename("Atlas")).await;
    let listed = parent(
        &mut client,
        &f,
        Parent::List(wire::ListDevices {
            family: f.family.to_string(),
        }),
    )
    .await;
    assert_eq!(listed.settings[0].name, "Atlas");
    assert_eq!(listed.settings[0].role, wire::BuddyRole::Buddy as i32);
    let error = client
        .parent_command(authenticated(
            wire::ParentCommandRequest {
                command: Some(rename("")),
            },
            &f.parent,
        ))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    assert_eq!(
        error.message(),
        "Give the Buddy a name of 1 to 40 characters."
    );
}
