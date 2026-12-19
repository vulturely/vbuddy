use super::*;
use crate::application::ports::runtime::gateway::Reply;
use fambuddy::grpc::device_command_request::Command as WireCommand;
use std::sync::Mutex;

#[derive(Default)]
struct Hub {
    requests: Mutex<Vec<wire::SpeakDeviceRequest>>,
    pieces: Option<Vec<Piece>>,
}
impl GatewayPort for Hub {
    fn mint_setup_code(&self, _: wire::MintSetupCodeRequest) -> Reply<wire::MintSetupCodeResponse> {
        Box::pin(async { Err("unused".into()) })
    }
    fn command(&self, _: WireCommand) -> Reply<wire::GatewayOutput> {
        Box::pin(async { Ok(wire::GatewayOutput::default()) })
    }
    fn watch(&self) -> Reply<tonic::codegen::BoxStream<wire::WatchDeviceResponse>> {
        Box::pin(async { Err("unused".into()) })
    }
    fn speak(
        &self,
        request: wire::SpeakDeviceRequest,
    ) -> Reply<tonic::codegen::BoxStream<wire::SpeakDeviceResponse>> {
        self.requests.lock().unwrap().push(request);
        let pieces = self.pieces.clone();
        Box::pin(async move {
            let pieces = pieces.ok_or("No family voice")?;
            Ok(Box::pin(tonic::codegen::tokio_stream::iter(pieces))
                as tonic::codegen::BoxStream<_>)
        })
    }
}
type Piece = Result<wire::SpeakDeviceResponse, tonic::Status>;
fn piece(pcm: &[u8]) -> wire::SpeakDeviceResponse {
    wire::SpeakDeviceResponse {
        pcm: pcm.to_vec(),
        sample_rate: 22_050,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_family_voice_is_asked_for_the_held_answer_or_a_cue() {
    let hub = Arc::new(Hub {
        pieces: Some(vec![Ok(piece(&[1, 0])), Ok(piece(&[2, 0]))]),
        ..Hub::default()
    });
    let voice = GatewayVoice {
        gateway: hub.clone(),
        handle: tokio::runtime::Handle::current(),
    };
    let (first, rest) = tokio::task::spawn_blocking(move || {
        let (first, rest) = voice
            .open(
                Spoken::Answer {
                    turn: "turn-1",
                    text: "Sunlight.",
                },
                Instant::now() + Duration::from_secs(2),
            )
            .unwrap();
        let rest: Vec<_> = rest.map(Result::unwrap).collect();
        (first, rest)
    })
    .await
    .unwrap();
    assert_eq!(first.samples, [1, 0]);
    assert_eq!(rest.last().unwrap().samples, [2, 0]);
    let requests = hub.requests.lock().unwrap();
    assert_eq!(
        requests[0].speech,
        Some(wire::speak_device_request::Speech::Answer(
            wire::SpokenAnswer {
                turn: "turn-1".into(),
                text: "Sunlight.".into(),
            }
        ))
    );
    assert_eq!(
        request(Spoken::Notice(Notice::Listening)).unwrap().speech,
        Some(wire::speak_device_request::Speech::Cue(
            wire::SpokenCue::Listening.into()
        ))
    );
    // A basic action's reply is never sent to the family server.
    assert!(request(Spoken::Action("The answer is 1776.")).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_family_voice_or_a_failed_first_piece_means_the_device_voice() {
    for pieces in [None, Some(vec![Err(tonic::Status::unavailable("down"))])] {
        let voice = GatewayVoice {
            gateway: Arc::new(Hub {
                pieces,
                ..Hub::default()
            }),
            handle: tokio::runtime::Handle::current(),
        };
        let opened = tokio::task::spawn_blocking(move || {
            voice
                .open(
                    Spoken::Notice(Notice::Paired),
                    Instant::now() + Duration::from_secs(2),
                )
                .is_some()
        })
        .await
        .unwrap();
        assert!(!opened);
    }
}

fn player(dir: &std::path::Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join("aplay");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\necho \"$@\" > {0}/args\ncat > {0}/heard\n",
            dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}
fn config(dir: &std::path::Path) -> Configuration {
    std::fs::write(dir.join("audio.lock"), b"").unwrap();
    Configuration {
        socket: dir.join("capture.sock"),
        speaker: "plughw:0,0".into(),
        ..Configuration::default()
    }
}
fn pcm(samples: &[u8]) -> Pcm {
    Pcm {
        samples: samples.to_vec(),
        sample_rate: 22_050,
    }
}

#[test]
fn server_audio_plays_at_its_own_rate_and_skips_waiting_pieces() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let output = AplayOutput {
        config: &config,
        player: player(dir.path()),
    };
    let started = std::cell::Cell::new(0);
    let gate = Gate {
        deadline: Instant::now() + Duration::from_secs(5),
        authorized: &|| true,
        started: &|| started.set(started.get() + 1),
    };
    let waiting = Pcm {
        samples: Vec::new(),
        sample_rate: 0,
    };
    let rest = vec![Ok(waiting), Ok(pcm(&[3, 4]))];
    assert!(output
        .play(pcm(&[1, 2]), Box::new(rest.into_iter()), &gate)
        .unwrap());
    assert_eq!(started.get(), 1);
    assert_eq!(
        std::fs::read(dir.path().join("heard")).unwrap(),
        [1, 2, 3, 4]
    );
    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    assert!(
        args.contains("-r 22050") && args.contains("-D plughw:0,0"),
        "{args}"
    );
}

#[test]
fn server_audio_stops_when_muted_failed_or_at_an_unusable_rate() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let output = AplayOutput {
        config: &config,
        player: player(dir.path()),
    };
    let allowed = std::cell::Cell::new(true);
    let gate = Gate {
        deadline: Instant::now() + Duration::from_secs(5),
        authorized: &|| allowed.get(),
        started: &|| allowed.set(false),
    };
    // Muted once speech started: the rest is never played.
    let rest = vec![Ok(pcm(&[3, 4]))];
    assert!(!output
        .play(pcm(&[1, 2]), Box::new(rest.into_iter()), &gate)
        .unwrap());
    let gate = Gate {
        deadline: Instant::now() + Duration::from_secs(5),
        authorized: &|| true,
        started: &|| {},
    };
    let failed: Vec<crate::Result<Pcm>> = vec![Err("dropped".into())];
    assert!(output
        .play(pcm(&[1, 2]), Box::new(failed.into_iter()), &gate)
        .is_err());
    let changed = vec![Ok(Pcm {
        samples: vec![5, 6],
        sample_rate: 16_000,
    })];
    assert!(!output
        .play(pcm(&[1, 2]), Box::new(changed.into_iter()), &gate)
        .unwrap());
    let odd = Pcm {
        samples: vec![1, 2],
        sample_rate: 4,
    };
    assert!(!output
        .play(odd, Box::new(std::iter::empty()), &gate)
        .unwrap());
}

#[test]
fn the_family_voice_works_from_the_agents_plain_speech_threads() {
    // The agent speaks from std threads outside the runtime, as on the device.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let voice = GatewayVoice {
        gateway: Arc::new(Hub {
            pieces: Some(vec![Ok(piece(&[1, 0])), Ok(piece(&[2, 0]))]),
            ..Hub::default()
        }),
        handle: runtime.handle().clone(),
    };
    let heard = std::thread::spawn(move || {
        let (first, rest) = voice
            .open(
                Spoken::Notice(Notice::Paired),
                Instant::now() + Duration::from_secs(2),
            )
            .expect("family voice");
        let rest: Vec<_> = rest.map(Result::unwrap).collect();
        (first.samples, rest.last().unwrap().samples.clone())
    })
    .join()
    .expect("speech thread");
    assert_eq!(heard, (vec![1, 0], vec![2, 0]));
}
