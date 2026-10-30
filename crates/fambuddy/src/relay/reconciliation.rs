//! Only an authenticated explicit lifecycle response permits destructive cleanup.
use super::wire as p;
use crate::{
    application::{remote_store::RemoteChannel, Hub},
    domain::Error,
};
use std::time::Duration;
use tonic::{transport::Channel, Request};

pub(super) async fn reconcile(
    hub: &Hub,
    remote: &RemoteChannel,
    channel: Channel,
) -> Result<bool, Error> {
    let id = remote.session.binding.channel;
    if !hub.endpoint_channel(id).await? {
        return Ok(true);
    }
    let mut client =
        p::fam_buddy_registry_service_client::FamBuddyRegistryServiceClient::new(channel);
    let mut request = Request::new(p::GetChannelStatusRequest {
        channel: id.to_string(),
    });
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {}", remote.credential)
            .parse()
            .map_err(|_| Error::Invalid)?,
    );
    request.set_timeout(Duration::from_secs(5));
    let status = client
        .get_channel_status(request)
        .await
        .map_err(|_| Error::Invalid)?
        .into_inner();
    use p::get_channel_status_response::State;
    match State::try_from(status.state).map_err(|_| Error::Invalid)? {
        State::Confirmed => {
            hub.resolve_setup(id, true).await?;
            Ok(true)
        }
        State::Revoked => {
            hub.resolve_setup(id, false).await?;
            Ok(false)
        }
        State::Pending | State::Unspecified => Err(Error::Invalid),
    }
}
