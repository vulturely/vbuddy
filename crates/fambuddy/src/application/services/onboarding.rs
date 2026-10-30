//! A physically supplied setup secret authenticates the new parent's MLS identity.
use super::{
    onboarding_store::{EndpointGrant, Invitation},
    remote_store::RemoteChannel,
    Hub,
};
use crate::{
    domain::{license::Feature, Error},
    relay::{self, Binding, Peer},
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use vulture_chat_crypto::bootstrap::Invite;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Setup {
    version: u8,
    registration: Uuid,
    channel: Uuid,
    origin: String,
    credential: String,
    peer: Peer,
}
impl Hub {
    pub async fn endpoint_channel(&self, channel: Uuid) -> Result<bool, Error> {
        let mut repository = self.repository.lock().await;
        let tx = repository.begin()?;
        let endpoint = tx.endpoint_channel(channel)?;
        tx.commit()?;
        Ok(endpoint)
    }
    pub async fn resolve_setup(&self, channel: Uuid, confirmed: bool) -> Result<(), Error> {
        let mut repository = self.repository.lock().await;
        let tx = repository.begin()?;
        tx.resolve_setup(channel, confirmed)?;
        tx.commit()?;
        if !confirmed {
            self.changed();
        }
        Ok(())
    }
    pub async fn setup_invitations(&self) -> Result<Vec<Invitation>, Error> {
        let mut repository = self.repository.lock().await;
        let tx = repository.begin()?;
        tx.prune_setups()?;
        let output = tx.invitations()?;
        tx.commit()?;
        Ok(output)
    }
    pub async fn confirm_setup(&self, id: Uuid) -> Result<(), Error> {
        let mut repository = self.repository.lock().await;
        let tx = repository.begin()?;
        tx.confirm_setup(id)?;
        tx.commit()?;
        self.changed();
        Ok(())
    }
    pub async fn accept_setup(&self, id: Uuid, packet: &[u8]) -> Result<Vec<u8>, Error> {
        let mut repository = self.repository.lock().await;
        let tx = repository.begin()?;
        tx.prune_setups()?;
        let record = tx.invitation(id)?;
        let now = chrono::Utc::now().timestamp_millis();
        let invite = Invite::parse(&record.code, now).map_err(|_| Error::Forbidden)?;
        let request_hash = format!("{:x}", Sha256::digest(packet));
        if let Some(response) = record.response {
            return if record.request_hash.as_deref() == Some(request_hash.as_str()) {
                Ok(response)
            } else {
                Err(Error::Forbidden)
            };
        }
        let plaintext = invite
            .open("request", packet, now)
            .map_err(|_| Error::Forbidden)?;
        let setup: Setup = serde_json::from_slice(&plaintext).map_err(|_| Error::Invalid)?;
        if setup.version != 1
            || setup.registration.is_nil()
            || setup.channel.is_nil()
            || self.relay_origin.as_deref() != Some(setup.origin.as_str())
            || setup.credential.len() != 68
            || !setup.credential.starts_with("vfr_")
            || !setup.credential[4..].bytes().all(|v| v.is_ascii_hexdigit())
        {
            return Err(Error::Invalid);
        }
        let device = tx.device(record.device)?;
        if !device.muted {
            return Err(Error::Forbidden);
        }
        self.require(&device, Feature::RemoteAccess)?;
        let enrolled = relay::initialize(
            Binding {
                channel: setup.channel,
                family: device.family,
                device: device.id,
            },
            setup.peer,
            now,
        )?;
        let grant = EndpointGrant {
            parent: Uuid::new_v4(),
            device: device.id,
            token: format!("vrp_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
        };
        let reply=serde_json::to_vec(&json!({"version":1,"registration":setup.registration,"origin":setup.origin,"binding":enrolled.session.binding,"peer":enrolled.session.own,"welcome":enrolled.welcome,"token":grant.token})).map_err(|_|Error::Storage)?;
        let response = invite
            .seal("response", &reply, now)
            .map_err(|_| Error::Storage)?;
        tx.add_endpoint_grant(&grant)?;
        tx.insert_remote(&RemoteChannel {
            parent: grant.parent,
            origin: setup.origin,
            credential: setup.credential,
            session: enrolled.session,
        })?;
        tx.consume_invitation(id, &request_hash, &response)?;
        tx.associate_setup(id, grant.parent, setup.channel)?;
        tx.commit()?;
        self.changed();
        Ok(response)
    }
}
