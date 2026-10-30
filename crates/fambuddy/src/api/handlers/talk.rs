use super::service::bearer;
use crate::{application::Hub, grpc as wire};
use std::{pin::Pin, time::Duration};
use tokio::sync::mpsc;
use tokio_stream::{wrappers::ReceiverStream, Stream};
use tonic::{Request, Response, Status};
use uuid::Uuid;

pub(super) type TalkStream =
    Pin<Box<dyn Stream<Item = Result<wire::OpenTalkResponse, Status>> + Send>>;

pub(super) async fn open(
    hub: Hub,
    request: Request<wire::OpenTalkRequest>,
) -> Result<Response<TalkStream>, Status> {
    let token = bearer(&request)?;
    let input = request.into_inner();
    let device =
        Uuid::parse_str(&input.device).map_err(|_| Status::invalid_argument("Invalid device"))?;
    let mut changes = hub.subscribe();
    let options = crate::domain::media::MediaOptions {
        video: input.video,
        ice_servers: input
            .ice_servers
            .into_iter()
            .map(|s| crate::domain::media::IceServer {
                urls: s.urls,
                username: s.username,
                credential: s.credential,
            })
            .collect(),
    };
    let session = hub.open_media(&token, device, input.offer, options).await?;
    changes.borrow_and_update();
    let (sender, receiver) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut heartbeat = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                _ = sender.closed() => break,
                _ = heartbeat.tick() => {},
                result = changes.changed() => if result.is_err() { break; },
            }
            let answer = hub.talk_answer(&token, device, session).await;
            let message = answer
                .map(|answer| wire::OpenTalkResponse {
                    session: session.to_string(),
                    answer,
                })
                .map_err(Status::from);
            let failed = message.is_err();
            if tokio::time::timeout(Duration::from_secs(2), sender.send(message))
                .await
                .is_err()
                || sender.is_closed()
                || failed
            {
                break;
            }
        }
        hub.close_talk(&token, device, session).await;
    });
    Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
}
