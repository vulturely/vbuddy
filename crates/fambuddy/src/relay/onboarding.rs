//! Setup receives only encrypted envelopes over an outbound, pinned TLS connection.
use super::wire as p;
use crate::{application::Hub, domain::Error};
use std::time::Duration;
use tonic::{
    transport::{ClientTlsConfig, Endpoint},
    Request,
};
use vulture_chat_crypto::bootstrap::Invite;

async fn enroll(hub: &Hub, origin: &str, code: &str) -> Result<(), Error> {
    let invite =
        Invite::parse(code, chrono::Utc::now().timestamp_millis()).map_err(|_| Error::Invalid)?;
    let endpoint = Endpoint::from_shared(origin.to_owned())
        .map_err(|_| Error::Invalid)?
        .tls_config(ClientTlsConfig::new().with_native_roots())
        .map_err(|_| Error::Invalid)?
        .connect_timeout(Duration::from_secs(10))
        .connect()
        .await
        .map_err(|_| Error::Invalid)?;
    let mut client =
        p::fam_buddy_registry_service_client::FamBuddyRegistryServiceClient::new(endpoint)
            .max_decoding_message_size(210_000)
            .max_encoding_message_size(210_000);
    let credential = format!("Bearer {}", invite.bearer())
        .parse()
        .map_err(|_| Error::Invalid)?;
    let mut request = Request::new(p::WatchEnrollmentRequest {
        invite: invite.id.clone(),
    });
    request.metadata_mut().insert("authorization", credential);
    request.set_timeout(Duration::from_secs(15));
    let mut stream = client
        .watch_enrollment(request)
        .await
        .map_err(|_| Error::Invalid)?
        .into_inner();
    while let Some(message) = stream.message().await.map_err(|_| Error::Invalid)? {
        if message.confirmed {
            hub.confirm_setup(invite.id.parse().map_err(|_| Error::Invalid)?)
                .await?;
            return Ok(());
        }
        if message.request.is_empty() {
            continue;
        }
        let response = hub
            .accept_setup(
                invite.id.parse().map_err(|_| Error::Invalid)?,
                &message.request,
            )
            .await?;
        let mut request = Request::new(p::RespondEnrollmentRequest {
            invite: invite.id.clone(),
            response,
        });
        request.metadata_mut().insert(
            "authorization",
            format!("Bearer {}", invite.bearer())
                .parse()
                .map_err(|_| Error::Invalid)?,
        );
        request.set_timeout(Duration::from_secs(5));
        client
            .respond_enrollment(request)
            .await
            .map_err(|_| Error::Invalid)?;
    }
    Err(Error::Invalid)
}
pub fn start(hub: Hub, origin: String) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if let Ok(invitations) = hub.setup_invitations().await {
                for invite in invitations {
                    let _ = enroll(&hub, &origin, &invite.code).await;
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    })
}
