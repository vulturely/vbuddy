//! The family server's voice, asked for with the device's own channel capability.
use super::wire as p;
use crate::{application::remote_store::RemoteChannel, domain::Error};
use std::time::Duration;
use tonic::{
    transport::{ClientTlsConfig, Endpoint},
    Request, Streaming,
};

/// One sentence of audio is a few hundred kilobytes at most.
const MAX_SENTENCE_BYTES: usize = 4 * 1024 * 1024 + 1024;

pub async fn synthesize(
    remote: &RemoteChannel,
    text: &str,
) -> Result<Streaming<p::SynthesizeSpeechResponse>, Error> {
    let channel = Endpoint::from_shared(remote.origin.clone())
        .map_err(|_| Error::Invalid)?
        .tls_config(ClientTlsConfig::new().with_native_roots())
        .map_err(|_| Error::Invalid)?
        .connect_timeout(Duration::from_secs(3))
        .connect()
        .await
        .map_err(|_| Error::Provider)?;
    let mut client =
        p::fam_buddy_registry_service_client::FamBuddyRegistryServiceClient::new(channel)
            .max_decoding_message_size(MAX_SENTENCE_BYTES);
    let mut request = Request::new(p::SynthesizeSpeechRequest {
        channel: remote.session.binding.channel.to_string(),
        text: text.into(),
    });
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {}", remote.credential)
            .parse()
            .map_err(|_| Error::Invalid)?,
    );
    request.set_timeout(Duration::from_secs(60));
    Ok(client
        .synthesize_speech(request)
        .await
        .map_err(|_| Error::Provider)?
        .into_inner())
}
