//! Streams the family server's voice to the device in pieces it accepts.
use super::service::bearer;
use crate::{
    application::{services::speech::Speech, Hub},
    grpc as wire,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::{wrappers::ReceiverStream, StreamExt as _};
use tonic::{Request, Response, Status};
use uuid::Uuid;

/// Well under the device's message limit.
const PIECE_BYTES: usize = 32 * 1024;

fn unavailable() -> Status {
    Status::unavailable("The family voice is unavailable.")
}

fn speech(request: wire::SpeakDeviceRequest) -> Result<Speech, Status> {
    use wire::speak_device_request::Speech as Wire;
    match request.speech {
        Some(Wire::Answer(answer)) => Ok(Speech::Answer {
            turn: Uuid::parse_str(&answer.turn)
                .map_err(|_| Status::invalid_argument("Invalid turn"))?,
            text: answer.text,
        }),
        Some(Wire::Cue(cue)) => match wire::SpokenCue::try_from(cue) {
            Ok(wire::SpokenCue::Paired) => Ok(Speech::Paired),
            Ok(wire::SpokenCue::Listening) => Ok(Speech::Listening),
            _ => Err(Status::invalid_argument("Unknown cue")),
        },
        None => Err(Status::invalid_argument("Nothing to say")),
    }
}

pub(super) async fn speak(
    hub: Hub,
    request: Request<wire::SpeakDeviceRequest>,
) -> Result<Response<super::stream::SpeechStream>, Status> {
    let token = bearer(&request)?;
    let job = hub.speech(&token, speech(request.into_inner())?).await?;
    let mut incoming = None;
    for remote in &job.channels {
        if let Ok(Ok(stream)) = tokio::time::timeout(
            Duration::from_secs(3),
            crate::relay::speech::synthesize(remote, &job.text),
        )
        .await
        {
            incoming = Some(stream);
            break;
        }
    }
    let mut incoming = incoming.ok_or_else(unavailable)?;
    let (sender, receiver) = mpsc::channel(4);
    tokio::spawn(async move {
        while let Some(sentence) = incoming.next().await {
            let Ok(sentence) = sentence else {
                let _ = sender.send(Err(unavailable())).await;
                return;
            };
            for piece in sentence.pcm.chunks(PIECE_BYTES) {
                let piece = wire::SpeakDeviceResponse {
                    pcm: piece.to_vec(),
                    sample_rate: sentence.sample_rate,
                };
                // The device stopped listening, for example when it was muted.
                if sender.send(Ok(piece)).await.is_err() {
                    return;
                }
            }
        }
    });
    Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
}
