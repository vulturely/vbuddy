use super::*;
use crate::application::ports::runtime::gateway::{GatewayPort, Reply};
use serde_json::Value;
use std::{collections::VecDeque, sync::Mutex};
type Events = tokio::sync::mpsc::Receiver<Result<wire::WatchDeviceResponse, tonic::Status>>;
type EventSender = tokio::sync::mpsc::Sender<Result<wire::WatchDeviceResponse, tonic::Status>>;
#[derive(Clone)]
struct Gateway {
    receiver: Arc<Mutex<Option<Events>>>,
    rosters: Arc<Mutex<VecDeque<Vec<wire::Speaker>>>>,
    commands: Arc<Mutex<Vec<Command>>>,
    fail: bool,
}
impl GatewayPort for Gateway {
    fn mint_setup_code(&self, _: wire::MintSetupCodeRequest) -> Reply<wire::MintSetupCodeResponse> {
        Box::pin(async { Err("unused".into()) })
    }
    fn command(&self, command: Command) -> Reply<wire::GatewayOutput> {
        let voices = matches!(command, Command::Voices(_));
        self.commands.lock().unwrap().push(command);
        let fail = self.fail && voices;
        let roster = self.rosters.lock().unwrap().pop_front().unwrap_or_default();
        Box::pin(async move {
            if fail {
                Err("Roster denied".into())
            } else {
                Ok(wire::GatewayOutput {
                    voices: roster,
                    ..Default::default()
                })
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
        let receiver = self.receiver.lock().unwrap().take();
        Box::pin(async move {
            if let Some(receiver) = receiver {
                Ok(
                    Box::pin(tonic::codegen::tokio_stream::wrappers::ReceiverStream::new(
                        receiver,
                    )) as tonic::codegen::BoxStream<_>,
                )
            } else {
                Err("Watch disconnected".into())
            }
        })
    }
}
fn snapshot() -> wire::GatewayOutput {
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
        ..Default::default()
    }
}
fn agent(dir: &std::path::Path, fail: bool) -> (Arc<Agent>, EventSender, Gateway) {
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    let gateway = Gateway {
        receiver: Arc::new(Mutex::new(Some(rx))),
        rosters: Arc::new(Mutex::new(VecDeque::new())),
        commands: Arc::new(Mutex::new(vec![])),
        fail,
    };
    let agent = Agent::new(
        crate::domain::configuration::Configuration {
            socket: dir.join("capture.sock"),
            capture_uid: unsafe { libc::getuid() },
            voice_feedback: false,
            ..Default::default()
        },
        gateway.clone(),
    );
    (agent, tx, gateway)
}
async fn wait(predicate: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !predicate() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mute_transition_refreshes_roster_and_accepts_an_authoritative_empty_result() {
    let dir = tempfile::tempdir().unwrap();
    let (mut agent, tx, gateway) = agent(dir.path(), false);
    Arc::get_mut(&mut agent).unwrap().config.webrtc = true;
    gateway.rosters.lock().unwrap().extend([
        vec![wire::Speaker {
            id: "enrolled".into(),
            samples: vec![wire::SpeakerSample {
                values: vec![1.0; 128],
            }],
        }],
        vec![],
    ]);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let host = tokio::spawn(run_until(
        Arc::clone(&agent),
        Box::pin(async move {
            let _ = stopped.await;
        }),
    ));
    let first = snapshot();
    tx.send(Ok(wire::WatchDeviceResponse {
        output: Some(first.clone()),
    }))
    .await
    .unwrap();
    wait(|| agent.bridge.lock().unwrap().known_speaker("enrolled")).await;
    assert!(agent.media.lock().unwrap().is_some());
    tx.send(Ok(wire::WatchDeviceResponse {
        output: Some(first.clone()),
    }))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(agent.bridge.lock().unwrap().known_speaker("enrolled"));
    assert_eq!(
        agent.bridge.lock().unwrap().voices[0].samples[0],
        vec![1.0; 128]
    );
    assert_eq!(
        gateway
            .commands
            .lock()
            .unwrap()
            .iter()
            .filter(|command| matches!(command, Command::Voices(_)))
            .count(),
        1
    );
    let mut muted = first;
    muted.settings[0].muted = true;
    tx.send(Ok(wire::WatchDeviceResponse {
        output: Some(muted),
    }))
    .await
    .unwrap();
    wait(|| !agent.bridge.lock().unwrap().known_speaker("enrolled")).await;
    assert!(agent.bridge.lock().unwrap().fresh(Instant::now()));
    assert!(!agent
        .bridge
        .lock()
        .unwrap()
        .wake("enrolled", Instant::now()));
    stop.send(()).unwrap();
    host.await.unwrap().unwrap();
    assert!(!agent.config.socket.exists());
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_roster_closes_auth_and_acknowledges_consumed_claim_once_without_speech() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, tx, gateway) = agent(dir.path(), true);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let host = tokio::spawn(run_until(
        Arc::clone(&agent),
        Box::pin(async move {
            let _ = stopped.await;
        }),
    ));
    let mut output = snapshot();
    output.playback = Some(wire::Playback {
        turn: "claimed".into(),
        text: "private".into(),
        expires_at: "2000-01-01T00:00:00Z".into(),
    });
    tx.send(Ok(wire::WatchDeviceResponse {
        output: Some(output),
    }))
    .await
    .unwrap();
    wait(|| {
        gateway
            .commands
            .lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, Command::Complete(_)))
    })
    .await;
    assert!(!agent.bridge.lock().unwrap().fresh(Instant::now()));
    assert!(agent.display_snapshot().messages.is_empty());
    stop.send(()).unwrap();
    host.await.unwrap().unwrap();
    assert_eq!(
        gateway
            .commands
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, Command::Complete(_)))
            .count(),
        1
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capture_server_rejects_kernel_peer_bad_framing_and_total_slow_drip_deadlines() {
    use std::io::{Read, Write};
    for body in [
        b"{\"action\":\"settings\"}\n".to_vec(),
        b"not-json\n".to_vec(),
        vec![b'x'; 360001],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (agent, _tx, _gateway) = agent(dir.path(), false);
        let (one, mut two) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            serve(&agent, one, Instant::now() + Duration::from_millis(100))
        });
        let _ = two.write_all(&body);
        let mut response = Vec::new();
        let _ = two.read_to_end(&mut response);
        let result = server.join().unwrap();
        if body.starts_with(b"{") {
            assert!(result.is_ok());
            assert!(serde_json::from_slice::<Value>(&response).unwrap()["muted"]
                .as_bool()
                .unwrap());
        } else {
            assert!(
                result.is_err()
                    || serde_json::from_slice::<Value>(&response)
                        .unwrap()
                        .get("error")
                        .is_some()
            );
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let (agent, _tx, _gateway) = agent(dir.path(), false);
    let (one, mut two) = UnixStream::pair().unwrap();
    let server =
        std::thread::spawn(move || serve(&agent, one, Instant::now() + Duration::from_millis(50)));
    let before = Instant::now();
    for _ in 0..10 {
        if two.write_all(b"x").is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(server.join().unwrap().is_err());
    assert!(before.elapsed() < Duration::from_millis(200));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_signal_driver() {
    let Some(directory) = std::env::var_os("FAMBUDDY_TEST_AGENT_SIGNAL") else {
        return;
    };
    let directory = std::path::PathBuf::from(directory);
    let (agent, tx, _gateway) = agent(&directory, false);
    tx.send(Ok(wire::WatchDeviceResponse {
        output: Some(snapshot()),
    }))
    .await
    .unwrap();
    let source = Arc::clone(&agent);
    let task = tokio::spawn(run(agent));
    wait(|| source.bridge.lock().unwrap().fresh(Instant::now())).await;
    tokio::task::yield_now().await;
    std::fs::write(directory.join("ready"), "ready").unwrap();
    task.await.unwrap().unwrap();
    assert!(!source.config.socket.exists());
}
#[test]
fn native_agent_sigterm_and_sigint_close_socket_and_join_background_workers() {
    for signal in [libc::SIGTERM, libc::SIGINT] {
        let dir = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "adapters::linux::agent::tests::native_signal_driver",
                "--nocapture",
            ])
            .env("FAMBUDDY_TEST_AGENT_SIGNAL", dir.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !dir.path().join("ready").exists() && Instant::now() < deadline {
            assert!(child.try_wait().unwrap().is_none());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(dir.path().join("ready").exists());
        std::thread::sleep(Duration::from_millis(20));
        unsafe {
            libc::kill(child.id() as i32, signal);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!dir.path().join("capture.sock").exists());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_capture_socket_is_replaced_and_malformed_watch_events_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("capture.sock");
    drop(UnixListener::bind(&socket).unwrap());
    let (actor, _tx, _gateway) = agent(dir.path(), false);
    run_until(actor, Box::pin(std::future::ready(())))
        .await
        .unwrap();
    assert!(!socket.exists());
    for event in [
        Ok(wire::WatchDeviceResponse { output: None }),
        Err(tonic::Status::permission_denied(
            "Private gateway diagnostics",
        )),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (actor, tx, _gateway) = agent(dir.path(), false);
        tx.send(event).await.unwrap();
        run_until(
            Arc::clone(&actor),
            Box::pin(tokio::time::sleep(Duration::from_millis(30))),
        )
        .await
        .unwrap();
        assert!(!actor.bridge.lock().unwrap().fresh(Instant::now()));
        assert!(actor.display_snapshot().messages.is_empty());
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_authoritative_voice_roster_is_never_partially_written_to_capture() {
    use std::io::{Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let (actor, _tx, _gateway) = agent(dir.path(), false);
    let mut output = snapshot();
    output.voices = (0..70)
        .map(|i| wire::Speaker {
            id: format!("speaker-{i}"),
            samples: vec![
                wire::SpeakerSample {
                    values: vec![f64::MAX; 128]
                };
                3
            ],
        })
        .collect();
    actor.receive(output).unwrap();
    let (one, mut two) = UnixStream::pair().unwrap();
    let server =
        std::thread::spawn(move || serve(&actor, one, Instant::now() + Duration::from_secs(1)));
    two.write_all(b"{\"action\":\"voices\"}\n").unwrap();
    let mut response = Vec::new();
    two.read_to_end(&mut response).unwrap();
    assert!(server.join().unwrap().is_err());
    assert!(response.is_empty());
}
