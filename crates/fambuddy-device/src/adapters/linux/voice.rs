//! Linux FamBuddy speech: the family server's voice through the local gateway, played with
//! `aplay`, and the device's own Piper voice when the server has nothing in time.
use super::audio::{reap, speak as native_speak, AudioLease};
use crate::{
    application::{
        ports::{
            runtime::{gateway::GatewayPort, Notice, SpeechOutput},
            voice::{Gate, LocalVoice, Pcm, PcmOutput, PcmPieces, ServerVoice, Spoken},
        },
        services::voice::{speak, Voices},
    },
    domain::configuration::Configuration,
};
use fambuddy::grpc as wire;
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tonic::codegen::tokio_stream::StreamExt as _;

/// How long a wait for the next piece lasts before the player checks mute and the deadline.
const WAIT_SLICE: Duration = Duration::from_millis(100);
/// Bytes written to the player between authorization checks (about a tenth of a second).
const WRITE_SLICE: usize = 4 * 1024;

/// What the family server is asked to say; never a basic action's reply, which stays on
/// the device.
fn request(spoken: Spoken<'_>) -> Option<wire::SpeakDeviceRequest> {
    use wire::speak_device_request::Speech;
    Some(wire::SpeakDeviceRequest {
        speech: Some(match spoken {
            Spoken::Answer { turn, text } => Speech::Answer(wire::SpokenAnswer {
                turn: turn.into(),
                text: text.into(),
            }),
            Spoken::Notice(Notice::Paired) => Speech::Cue(wire::SpokenCue::Paired.into()),
            Spoken::Notice(Notice::Listening) => Speech::Cue(wire::SpokenCue::Listening.into()),
            Spoken::Action(_) => return None,
        }),
    })
}

/// The family server's voice, asked for through the local hub.
pub struct GatewayVoice {
    pub gateway: Arc<dyn GatewayPort>,
    pub handle: tokio::runtime::Handle,
}
impl ServerVoice for GatewayVoice {
    fn open<'a>(&'a self, spoken: Spoken<'_>, until: Instant) -> Option<(Pcm, PcmPieces<'a>)> {
        let wait = until.checked_duration_since(Instant::now())?;
        let reply = self.gateway.speak(request(spoken)?);
        // The agent speaks from plain threads, so timers are created inside the runtime.
        let (first, stream) = self
            .handle
            .block_on(async move {
                tokio::time::timeout(wait, async move {
                    let mut stream = reply.await.ok()?;
                    let first = stream.next().await?.ok()?;
                    Some((first, stream))
                })
                .await
            })
            .ok()??;
        let first = Pcm {
            samples: first.pcm,
            sample_rate: first.sample_rate,
        };
        let handle = self.handle.clone();
        Some((first, Box::new(Pieces { stream, handle })))
    }
}

/// The rest of the server's audio. An empty piece means nothing has arrived yet, so the
/// player can check mute and its deadline while the next sentence is made.
struct Pieces {
    stream: tonic::codegen::BoxStream<wire::SpeakDeviceResponse>,
    handle: tokio::runtime::Handle,
}
impl Iterator for Pieces {
    type Item = crate::Result<Pcm>;
    fn next(&mut self) -> Option<Self::Item> {
        let stream = &mut self.stream;
        match self
            .handle
            .block_on(async move { tokio::time::timeout(WAIT_SLICE, stream.next()).await })
        {
            Err(_) => Some(Ok(Pcm {
                samples: Vec::new(),
                sample_rate: 0,
            })),
            Ok(None) => None,
            Ok(Some(Ok(piece))) => Some(Ok(Pcm {
                samples: piece.pcm,
                sample_rate: piece.sample_rate,
            })),
            Ok(Some(Err(_))) => Some(Err("The family voice stopped".into())),
        }
    }
}

/// Plays raw PCM through `aplay` on the configured speaker, holding the audio lease.
pub struct AplayOutput<'a> {
    pub config: &'a Configuration,
    pub player: PathBuf,
}
impl PcmOutput for AplayOutput<'_> {
    fn play(&self, first: Pcm, rest: PcmPieces<'_>, gate: &Gate<'_>) -> crate::Result<bool> {
        let rate = first.sample_rate;
        if !(8_000..=48_000).contains(&rate) {
            return Ok(false);
        }
        let Some(lease) = AudioLease::acquire(
            &self.config.socket,
            true,
            gate.deadline.min(Instant::now() + Duration::from_secs(2)),
            gate.authorized,
        )?
        else {
            return Ok(false);
        };
        let mut command = Command::new(&self.player);
        command
            .args([
                "-q",
                "-D",
                &self.config.speaker,
                "-t",
                "raw",
                "-f",
                "S16_LE",
            ])
            .args(["-r", &rate.to_string(), "-c", "1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        lease.inherit(&mut command);
        let mut player = command.spawn()?;
        let result = (|| {
            let mut input = player.stdin.take().ok_or("Missing player input")?;
            let allowed = || Instant::now() < gate.deadline && (gate.authorized)();
            let mut started = false;
            for piece in std::iter::once(Ok(first)).chain(rest) {
                if !allowed() {
                    return Ok(false);
                }
                let piece = piece?;
                if piece.samples.is_empty() {
                    continue;
                }
                if piece.sample_rate != rate {
                    return Ok(false);
                }
                for slice in piece.samples.chunks(WRITE_SLICE) {
                    if !allowed() {
                        return Ok(false);
                    }
                    let mut slice = slice.to_vec();
                    crate::domain::volume::scale(&mut slice, super::volume::level());
                    input.write_all(&slice)?;
                    if !started {
                        started = true;
                        (gate.started)();
                    }
                }
            }
            drop(input);
            while allowed() {
                if let Some(status) = player.try_wait()? {
                    return Ok(status.success());
                }
                thread::sleep(Duration::from_millis(20));
            }
            Ok(false)
        })();
        let cleanup = reap(&mut player);
        cleanup?;
        result
    }
}

/// The device's own Piper voice.
pub struct NativeVoice<'a>(pub &'a Configuration);
impl LocalVoice for NativeVoice<'_> {
    fn speak(&self, text: &str, gate: &Gate<'_>) -> crate::Result<bool> {
        native_speak(self.0, text, gate.deadline, gate.authorized, gate.started)
    }
}

/// The agent's speech: the family voice first, the device voice otherwise.
pub struct DeviceSpeech {
    pub gateway: Arc<dyn GatewayPort>,
    pub handle: tokio::runtime::Handle,
}
impl SpeechOutput for DeviceSpeech {
    fn speak(
        &self,
        config: &Configuration,
        spoken: Spoken<'_>,
        deadline: Instant,
        authorized: &dyn Fn() -> bool,
        started: &dyn Fn(),
    ) -> crate::Result<bool> {
        let server = GatewayVoice {
            gateway: self.gateway.clone(),
            handle: self.handle.clone(),
        };
        let output = AplayOutput {
            config,
            player: PathBuf::from("aplay"),
        };
        let voices = Voices {
            server: &server,
            output: &output,
            local: &NativeVoice(config),
        };
        speak(
            &voices,
            spoken,
            &Gate {
                deadline,
                authorized,
                started,
            },
        )
    }
}

#[cfg(test)]
#[path = "../../tests/linux/voice.rs"]
mod tests;
