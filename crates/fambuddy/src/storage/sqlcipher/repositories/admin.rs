use super::{credentials::*, transaction::SqlCipherTransaction, Store};
use crate::{
    application::{admin_store::*, administration::Administration, contracts::PairedPhone},
    domain::Error,
};
use rusqlite::{params, OptionalExtension};
use uuid::Uuid;
// Compatibility facade. Policy is implemented by the application service.
impl Store {
    pub fn enroll(&mut self, device: Uuid, samples: Vec<Vec<f64>>) -> Result<Uuid, Error> {
        Administration::new(self).enroll(device, samples)
    }
    pub fn initialize(&mut self) -> Result<(Uuid, Uuid, String), Error> {
        Administration::new(self).initialize()
    }
    pub fn phone_code(&mut self) -> Result<String, Error> {
        Administration::new(self).phone_code()
    }
    pub fn pair_phone(&mut self, code: &str) -> Result<PairedPhone, Error> {
        Administration::new(self).pair_phone(code)
    }
    pub fn revoke_phones(&mut self) -> Result<(), Error> {
        Administration::new(self).revoke_phones()
    }
    #[cfg(feature = "remote-relay")]
    pub fn relay_code(&mut self) -> Result<String, Error> {
        Administration::new(self).relay_code()
    }
}
impl AdministrationRepository for SqlCipherTransaction<'_> {
    fn device_count(&self) -> Result<i64, Error> {
        Ok(self
            .0
            .query_row("SELECT count(*) FROM devices", [], |r| r.get(0))?)
    }
    fn create_device(&self, d: &InitialDevice) -> Result<(), Error> {
        self.0.execute(
            "INSERT INTO devices(id,family,token_hash) VALUES(?1,?2,?3)",
            params![d.device.to_string(), d.family.to_string(), d.token_hash],
        )?;
        Ok(())
    }
    fn active_family(&self) -> Result<Uuid, Error> {
        uuid(self.0.query_row(
            "SELECT family FROM devices WHERE revoked=0 LIMIT 1",
            [],
            |r| r.get(0),
        )?)
    }
    fn save_pairing(&self, p: &PairingCode) -> Result<(), Error> {
        self.0.execute(
            "INSERT INTO pairings(token_hash,family,expires) VALUES(?1,?2,?3)",
            params![p.token_hash, p.family.to_string(), p.expires],
        )?;
        Ok(())
    }
    fn pairing_family(&self, token_hash: &str, now: i64) -> Result<Uuid, Error> {
        uuid(
            self.0
                .query_row(
                    "SELECT family FROM pairings WHERE token_hash=?1 AND used=0 AND expires>?2",
                    params![token_hash, now],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Error::Forbidden)?,
        )
    }
    fn save_phone(&self, p: &PhoneSession) -> Result<(), Error> {
        self.0.execute(
            "INSERT INTO phones(id,family,token_hash,expires,paired,seen) VALUES(?1,?2,?3,?4,?5,?5)",
            params![
                p.id.to_string(),
                p.family.to_string(),
                p.token_hash,
                p.expires,
                super::credentials::time()
            ],
        )?;
        Ok(())
    }
    fn all_phones(&self) -> Result<Vec<crate::application::models::PhoneSummary>, Error> {
        super::identity::phones(&self.0, None)
    }
    fn revoke_any_phone(&self, phone: Uuid) -> Result<(), Error> {
        super::identity::revoke_phone(&self.0, None, phone)
    }
    fn consume_pairing(&self, token_hash: &str) -> Result<(), Error> {
        self.0.execute(
            "UPDATE pairings SET used=1 WHERE token_hash=?1",
            params![token_hash],
        )?;
        Ok(())
    }
    fn revoke_all_authority(&self) -> Result<(), Error> {
        self.0.execute_batch("UPDATE phones SET revoked=1; UPDATE endpoint_grants SET revoked=1; DELETE FROM remote_channels; DELETE FROM setup_invitations; DELETE FROM pairings; DELETE FROM talks; UPDATE turns SET body=NULL,completed=1,stage='Cancelled'; DELETE FROM conversation_exchanges;")?;
        Ok(())
    }
    fn speaker_count(&self, device: Uuid) -> Result<i64, Error> {
        Ok(self.0.query_row(
            "SELECT count(*) FROM speakers WHERE device=?1",
            params![device.to_string()],
            |r| r.get(0),
        )?)
    }
    fn insert_speaker(&self, device: Uuid, id: Uuid, samples: &[Vec<f64>]) -> Result<(), Error> {
        self.0.execute(
            "INSERT INTO speakers(id,device,samples) VALUES(?1,?2,?3)",
            params![
                id.to_string(),
                device.to_string(),
                serde_json::to_string(samples).map_err(|_| Error::Invalid)?
            ],
        )?;
        Ok(())
    }
    #[cfg(feature = "remote-relay")]
    fn invitation_devices(&self) -> Result<Vec<Uuid>, Error> {
        let mut statement = self
            .0
            .prepare("SELECT id FROM devices WHERE revoked=0 ORDER BY id LIMIT 2")?;
        let rows = statement.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|r| uuid(r?)).collect()
    }
    #[cfg(feature = "remote-relay")]
    fn save_invitation(
        &self,
        r: &crate::application::onboarding_store::NewInvitation,
    ) -> Result<(), Error> {
        self.0.execute("DELETE FROM setup_invitations WHERE device=?1 AND request_hash IS NULL AND response IS NULL",params![r.device.to_string()])?;
        self.0.execute(
            "INSERT INTO setup_invitations(id,device,code,expires) VALUES(?1,?2,?3,?4)",
            params![r.id, r.device.to_string(), r.code, r.expires],
        )?;
        Ok(())
    }
}
