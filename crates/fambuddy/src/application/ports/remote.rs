//! Persistence port for endpoint-only remote approval credentials and MLS state.
#[cfg(feature = "remote-relay")]
use crate::{domain::Error, relay::Session};
#[cfg(feature = "remote-relay")]
use uuid::Uuid;

#[cfg(feature = "remote-relay")]
pub struct RemoteChannel {
    pub parent: Uuid,
    pub origin: String,
    pub credential: String,
    pub session: Session,
}

pub trait RemoteRepository {
    #[cfg(feature = "remote-relay")]
    fn remote_channels(&self) -> Result<Vec<RemoteChannel>, Error>;
    #[cfg(feature = "remote-relay")]
    fn remote_count(&self) -> Result<i64, Error>;
    #[cfg(feature = "remote-relay")]
    fn store_remote(&self, channel: &RemoteChannel) -> Result<(), Error>;
    #[cfg(feature = "remote-relay")]
    fn insert_remote(&self, channel: &RemoteChannel) -> Result<(), Error> {
        super::policies::insert_remote(self, channel)
    }
    #[cfg(feature = "remote-relay")]
    fn store_remote_state(&self, channel: Uuid, session: &Session) -> Result<bool, Error>;
    #[cfg(feature = "remote-relay")]
    fn save_remote(&self, channel: Uuid, session: &Session) -> Result<(), Error> {
        super::policies::save_remote(self, channel, session)
    }
    #[cfg(feature = "remote-relay")]
    fn remove_remote(&self, channel: Uuid, parent: Uuid) -> Result<(), Error>;
}
