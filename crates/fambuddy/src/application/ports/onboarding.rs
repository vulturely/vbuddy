//! Secret invitation and endpoint authority stay inside encrypted device storage.
use crate::domain::Error;
use uuid::Uuid;

#[cfg(feature = "remote-relay")]
pub struct NewInvitation {
    pub id: String,
    pub device: Uuid,
    pub code: String,
    pub expires: i64,
}

pub struct Invitation {
    pub id: Uuid,
    pub device: Uuid,
    pub code: String,
    pub response: Option<Vec<u8>>,
    pub request_hash: Option<String>,
}
pub struct EndpointGrant {
    pub parent: Uuid,
    pub device: Uuid,
    pub token: String,
}
pub trait OnboardingRepository: super::repository::IdentityRepository {
    fn endpoint_channel(&self, channel: Uuid) -> Result<bool, Error>;
    fn setup_parent(&self, channel: Uuid) -> Result<Uuid, Error>;
    fn remove_channel_invitations(&self, channel: Uuid) -> Result<(), Error>;
    fn resolve_setup(&self, channel: Uuid, confirmed: bool) -> Result<(), Error> {
        super::policies::resolve_setup(self, channel, confirmed)
    }
    fn prune_setups(&self) -> Result<(), Error>;
    fn associate_setup(&self, invite: Uuid, parent: Uuid, channel: Uuid) -> Result<(), Error>;
    fn remove_pending_setup(&self, invite: Uuid) -> Result<bool, Error>;
    fn remove_invitation(&self, invite: Uuid) -> Result<(), Error>;
    fn confirm_setup(&self, invite: Uuid) -> Result<(), Error> {
        super::policies::confirm_setup(self, invite)
    }
    fn invitations(&self) -> Result<Vec<Invitation>, Error>;
    fn invitation(&self, id: Uuid) -> Result<Invitation, Error>;
    fn consume_invitation(
        &self,
        id: Uuid,
        request_hash: &str,
        response: &[u8],
    ) -> Result<(), Error> {
        super::policies::consume_invitation(self, id, request_hash, response)
    }
    fn store_invitation_response(
        &self,
        id: Uuid,
        request_hash: &str,
        response: &[u8],
    ) -> Result<bool, Error>;
    fn endpoint_count(&self, device: Uuid) -> Result<i64, Error>;
    fn store_endpoint_grant(&self, grant: &EndpointGrant) -> Result<(), Error>;
    fn add_endpoint_grant(&self, grant: &EndpointGrant) -> Result<(), Error> {
        super::policies::add_endpoint_grant(self, grant)
    }
}
