//! Approval notices to the family server, sent with the device's own channel capability.
//! Only the channel, a kind and the turn's random id are sent; never any text.
use super::wire as p;
use crate::{
    application::{
        models::ApprovalNotice, ports::approvals::ApprovalNotifier, remote_store::RemoteChannel,
    },
    domain::{policy::ApprovalKind, Error},
};
use async_trait::async_trait;
use std::time::Duration;
use tonic::{
    transport::{ClientTlsConfig, Endpoint},
    Request,
};

/// The family server's `NotifyApproval`, at the channel's pinned origin.
pub struct RegistryNotifier;

#[async_trait]
impl ApprovalNotifier for RegistryNotifier {
    async fn notify(&self, remote: &RemoteChannel, notice: ApprovalNotice) -> Result<(), Error> {
        let channel = Endpoint::from_shared(remote.origin.clone())
            .map_err(|_| Error::Invalid)?
            .tls_config(ClientTlsConfig::new().with_native_roots())
            .map_err(|_| Error::Invalid)?
            .connect_timeout(Duration::from_secs(3))
            .connect()
            .await
            .map_err(|_| Error::Provider)?;
        let mut client =
            p::fam_buddy_registry_service_client::FamBuddyRegistryServiceClient::new(channel);
        let mut request = Request::new(request(remote, notice));
        request.metadata_mut().insert(
            "authorization",
            format!("Bearer {}", remote.credential)
                .parse()
                .map_err(|_| Error::Invalid)?,
        );
        request.set_timeout(Duration::from_secs(5));
        client
            .notify_approval(request)
            .await
            .map_err(|_| Error::Provider)?;
        Ok(())
    }
}

fn request(remote: &RemoteChannel, notice: ApprovalNotice) -> p::NotifyApprovalRequest {
    p::NotifyApprovalRequest {
        channel: remote.session.binding.channel.to_string(),
        kind: match notice.kind {
            ApprovalKind::Question => p::ApprovalKind::Question,
            ApprovalKind::Answer => p::ApprovalKind::Answer,
        } as i32,
        turn: notice.turn.to_string(),
    }
}
