//! Authenticated pushed snapshots. Periodic revalidation bounds out-of-process revocation.
use super::service::bearer;
use crate::{
    application::Hub,
    domain::Error,
    grpc as wire,
    protocol::{DeviceCommand, Output, ParentCommand},
};
use std::{pin::Pin, time::Duration};
use tokio::sync::mpsc;
use tokio_stream::{wrappers::ReceiverStream, Stream};
use tonic::{Request, Response, Status};
use uuid::Uuid;

pub(super) type ParentStream =
    Pin<Box<dyn Stream<Item = Result<wire::WatchParentResponse, Status>> + Send>>;
pub(super) type DeviceStream =
    Pin<Box<dyn Stream<Item = Result<wire::WatchDeviceResponse, Status>> + Send>>;
/// A parent app that has not taken the previous snapshot within this time is gone.
const PARENT_SEND: Duration = Duration::from_secs(15);
/// Consecutive storage hiccups tolerated before a parent stream reports the failure.
const STORAGE_RETRIES: u8 = 3;

/// Storage hiccups are retried at the next check instead of ending the stream;
/// any other failure, such as revoked access, is sent so the stream fails closed.
fn retry_storage(
    result: Result<Output, Error>,
    failures: &mut u8,
) -> Option<Result<Output, Error>> {
    match result {
        Err(Error::Storage) if *failures < STORAGE_RETRIES => {
            *failures += 1;
            None
        }
        result => {
            if result.is_ok() {
                *failures = 0;
            }
            Some(result)
        }
    }
}

pub(super) type SpeechStream =
    Pin<Box<dyn Stream<Item = Result<wire::SpeakDeviceResponse, Status>> + Send>>;

pub(super) async fn parent(
    hub: Hub,
    request: Request<wire::WatchParentRequest>,
) -> Result<Response<ParentStream>, Status> {
    let token = bearer(&request)?;
    let family = Uuid::parse_str(&request.into_inner().family)
        .map_err(|_| Status::invalid_argument("Invalid household"))?;
    let mut changes = hub.subscribe();
    let initial = hub.parent(&token, ParentCommand::List { family }).await?;
    let (sender, receiver) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut output = Some(initial);
        let mut previous = String::new();
        let mut failures = 0;
        let mut authority_check = tokio::time::interval(Duration::from_secs(5));
        authority_check.tick().await;
        loop {
            let result = match output.take() {
                Some(output) => Some(Ok(output)),
                None => retry_storage(
                    hub.parent(&token, ParentCommand::List { family }).await,
                    &mut failures,
                ),
            };
            if let Some(result) = result {
                let snapshot = result
                    .as_ref()
                    .ok()
                    .and_then(|value| serde_json::to_string(value).ok());
                if snapshot.as_ref() != Some(&previous) {
                    if let Some(snapshot) = snapshot {
                        previous = snapshot;
                    }
                    let message = result.map_err(Status::from).and_then(|output| {
                        Ok(wire::WatchParentResponse {
                            output: Some(output.try_into()?),
                        })
                    });
                    let failed = message.is_err();
                    if tokio::time::timeout(PARENT_SEND, sender.send(message))
                        .await
                        .is_err()
                        || sender.is_closed()
                        || failed
                    {
                        break;
                    }
                }
            }
            tokio::select! {
                _ = sender.closed() => break,
                result = changes.changed() => if result.is_err() { break; },
                _ = authority_check.tick() => {},
            }
        }
    });
    Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
}

pub(super) async fn device(
    hub: Hub,
    request: Request<wire::WatchDeviceRequest>,
) -> Result<Response<DeviceStream>, Status> {
    let token = bearer(&request)?;
    let mut changes = hub.subscribe();
    let initial = hub.device(&token, DeviceCommand::Poll {}).await?;
    let (sender, receiver) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut output = Some(initial);
        // A verified heartbeat keeps the device's two-second fail-closed freshness bound.
        let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
        heartbeat.tick().await;
        loop {
            let result = match output.take() {
                Some(output) => Ok(output),
                None => hub.device(&token, DeviceCommand::Poll {}).await,
            };
            let message = result.map_err(Status::from).and_then(|output| {
                Ok(wire::WatchDeviceResponse {
                    output: Some(output.try_into()?),
                })
            });
            let failed = message.is_err();
            if tokio::time::timeout(Duration::from_secs(2), sender.send(message))
                .await
                .is_err()
                || sender.is_closed()
                || failed
            {
                break;
            }
            tokio::select! {
                _ = sender.closed() => break,
                result = changes.changed() => if result.is_err() { break; },
                _ = heartbeat.tick() => {},
            }
        }
    });
    Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
}

#[cfg(test)]
mod tests {
    use super::{retry_storage, STORAGE_RETRIES};
    use crate::{domain::Error, protocol::Output};

    #[test]
    fn storage_hiccups_are_retried_but_other_failures_end_the_stream() {
        let mut failures = 0;
        for _ in 0..STORAGE_RETRIES {
            assert!(retry_storage(Err(Error::Storage), &mut failures).is_none());
        }
        assert!(matches!(
            retry_storage(Err(Error::Storage), &mut failures),
            Some(Err(Error::Storage))
        ));
        assert!(matches!(
            retry_storage(Ok(Output::default()), &mut failures),
            Some(Ok(_))
        ));
        assert_eq!(failures, 0);
        assert!(retry_storage(Err(Error::Storage), &mut failures).is_none());
        assert!(matches!(
            retry_storage(Err(Error::Forbidden), &mut failures),
            Some(Err(Error::Forbidden))
        ));
    }
}
