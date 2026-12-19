//! Persistence operations used by the local administration service.
use crate::domain::Error;
use uuid::Uuid;

pub struct InitialDevice {
    pub family: Uuid,
    pub device: Uuid,
    pub token_hash: String,
}
pub struct PairingCode {
    pub family: Uuid,
    pub token_hash: String,
    pub expires: i64,
}
pub struct PhoneSession {
    pub id: Uuid,
    pub family: Uuid,
    pub token_hash: String,
    pub expires: i64,
}
pub trait AdministrationRepository {
    fn device_count(&self) -> Result<i64, Error>;
    /// Every live phone session on this device, whatever family it belongs to, for the
    /// hub's command line. A parent's own listing is family-scoped: see
    /// `IdentityRepository::phones`.
    fn all_phones(&self) -> Result<Vec<crate::application::models::PhoneSummary>, Error>;
    /// Ends one phone's session from the command line, without a family to check it
    /// against. A parent's revoke is family-scoped: see `IdentityRepository::revoke_phone`.
    fn revoke_any_phone(&self, phone: Uuid) -> Result<(), Error>;
    fn create_device(&self, device: &InitialDevice) -> Result<(), Error>;
    fn active_family(&self) -> Result<Uuid, Error>;
    fn save_pairing(&self, pairing: &PairingCode) -> Result<(), Error>;
    fn pairing_family(&self, token_hash: &str, now: i64) -> Result<Uuid, Error>;
    fn save_phone(&self, phone: &PhoneSession) -> Result<(), Error>;
    fn consume_pairing(&self, token_hash: &str) -> Result<(), Error>;
    fn revoke_all_authority(&self) -> Result<(), Error>;
    fn speaker_count(&self, device: Uuid) -> Result<i64, Error>;
    fn insert_speaker(&self, device: Uuid, id: Uuid, samples: &[Vec<f64>]) -> Result<(), Error>;
    #[cfg(feature = "remote-relay")]
    fn invitation_devices(&self) -> Result<Vec<Uuid>, Error>;
    #[cfg(feature = "remote-relay")]
    fn save_invitation(&self, record: &super::onboarding_store::NewInvitation)
        -> Result<(), Error>;
}
