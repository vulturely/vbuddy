//! Local enrollment and persistence of every MLS state transition before use.
use super::{remote_store::RemoteChannel, repository::Transaction, Hub};
use crate::{
    domain::{license::Feature, Error},
    relay::{self, Binding, Enrollment, Envelope, Peer},
};
use chrono::Utc;
use serde_json::Value;
use uuid::Uuid;

pub struct RemoteSetup {
    pub device: Uuid,
    pub channel: Uuid,
    pub origin: String,
    pub credential: String,
    pub peer: Peer,
}
impl Hub {
    /// A channel serves only while its parent and device are current and the device's
    /// license includes Remote access. Unlicensed channels are kept, not served.
    fn active(&self, transaction: &dyn Transaction, channel: &RemoteChannel) -> Result<(), Error> {
        let binding = &channel.session.binding;
        let device = transaction.device(binding.device)?;
        if device.family != binding.family
            || !transaction.parent_alive(&channel.parent.to_string(), binding.family)?
        {
            return Err(Error::Forbidden);
        }
        self.require(&device, Feature::RemoteAccess)
    }
    pub fn with_relay(mut self, origin: String) -> Result<Self, Error> {
        let uri: tonic::codegen::http::Uri = origin.parse().map_err(|_| Error::Invalid)?;
        if uri.scheme_str() != Some("https")
            || uri.authority().is_none()
            || uri.port_u16().is_some_and(|port| port != 443)
            || origin.contains('@')
            || uri
                .path_and_query()
                .is_some_and(|path| path.as_str() != "/")
        {
            return Err(Error::Invalid);
        }
        self.relay_origin = Some(origin.trim_end_matches('/').into());
        Ok(self)
    }
    pub async fn enable_remote(
        &self,
        token: &str,
        setup: RemoteSetup,
    ) -> Result<Enrollment, Error> {
        if self.relay_origin.as_deref() != Some(setup.origin.as_str())
            || setup.credential.len() != 68
            || !setup.credential.starts_with("vfr_")
            || !setup.credential[4..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(Error::Invalid);
        }
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let parent = transaction.parent(token)?;
        let device = transaction.device(setup.device)?;
        if device.family != parent.family || parent.device.is_some_and(|id| id != device.id) {
            return Err(Error::Forbidden);
        }
        self.require(&device, Feature::RemoteAccess)?;
        let enrolled = relay::initialize(
            Binding {
                channel: setup.channel,
                family: parent.family,
                device: device.id,
            },
            setup.peer,
            Utc::now().timestamp_millis(),
        )?;
        // The returned state stays within the trusted local API adapter; only public
        // identity and Welcome are serialized into its protobuf response.
        let state = serde_json::to_string(&enrolled.session).map_err(|_| Error::Storage)?;
        transaction.insert_remote(&RemoteChannel {
            parent: parent.id,
            origin: setup.origin,
            credential: setup.credential,
            session: serde_json::from_str(&state).map_err(|_| Error::Storage)?,
        })?;
        transaction.commit()?;
        self.changed();
        Ok(enrolled)
    }
    pub async fn disable_remote(&self, token: &str, channel: Uuid) -> Result<(), Error> {
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let parent = transaction.parent(token)?;
        transaction.remove_remote(channel, parent.id)?;
        transaction.commit()?;
        self.changed();
        Ok(())
    }
    pub async fn remote_channels(&self) -> Result<Vec<RemoteChannel>, Error> {
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let channels = transaction
            .remote_channels()?
            .into_iter()
            .filter(|channel| {
                self.relay_origin.as_deref() == Some(channel.origin.as_str())
                    && self.active(transaction.as_ref(), channel).is_ok()
            })
            .collect();
        transaction.commit()?;
        Ok(channels)
    }
    pub async fn open_remote(
        &self,
        channel: Uuid,
        ciphertext: &[u8],
    ) -> Result<(Uuid, Envelope), Error> {
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let mut record = transaction
            .remote_channels()?
            .into_iter()
            .find(|value| value.session.binding.channel == channel)
            .ok_or(Error::Forbidden)?;
        self.active(transaction.as_ref(), &record)?;
        let message = relay::receive(
            &mut record.session,
            ciphertext,
            Utc::now().timestamp_millis(),
        )?;
        transaction.save_remote(channel, &record.session)?;
        transaction.commit()?;
        Ok((record.parent, message))
    }
    pub async fn seal_remote(&self, channel: Uuid, payload: Value) -> Result<Vec<u8>, Error> {
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let mut record = transaction
            .remote_channels()?
            .into_iter()
            .find(|value| value.session.binding.channel == channel)
            .ok_or(Error::Forbidden)?;
        self.active(transaction.as_ref(), &record)?;
        let ciphertext = relay::send(&mut record.session, payload, Utc::now().timestamp_millis())?;
        transaction.save_remote(channel, &record.session)?;
        transaction.commit()?;
        Ok(ciphertext)
    }
    pub async fn remote_parent(&self, token: &str, expected: Uuid) -> Result<(), Error> {
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        if transaction.parent(token)?.id != expected {
            return Err(Error::Forbidden);
        }
        transaction.commit()
    }
}
