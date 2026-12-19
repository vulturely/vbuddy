//! Local administration policy; every workflow retains one immediate transaction.
use super::{
    admin_store::*,
    contracts::PairedPhone,
    credentials::{hash, secret, time},
    repository::Repository,
};
use crate::domain::{session, Error};
use chrono::Utc;
use uuid::Uuid;

pub struct Administration<'a> {
    repository: &'a mut dyn Repository,
}
impl<'a> Administration<'a> {
    pub fn new(repository: &'a mut dyn Repository) -> Self {
        Self { repository }
    }
    pub fn enroll(&mut self, device: Uuid, samples: Vec<Vec<f64>>) -> Result<Uuid, Error> {
        let tx = self.repository.begin()?;
        let d = tx.device(device)?;
        if !d.muted
            || !(3..=8).contains(&samples.len())
            || samples.iter().any(|s| {
                s.len() != 128
                    || !s.iter().all(|v| v.is_finite())
                    || s.iter().map(|v| v * v).sum::<f64>() < 0.01
            })
        {
            return Err(Error::Invalid);
        }
        if tx.speaker_count(device)? >= 8 {
            return Err(Error::Invalid);
        }
        let id = Uuid::new_v4();
        tx.insert_speaker(device, id, &samples)?;
        tx.commit()?;
        Ok(id)
    }
    pub fn initialize(&mut self) -> Result<(Uuid, Uuid, String), Error> {
        let tx = self.repository.begin()?;
        if tx.device_count()? != 0 {
            return Err(Error::Invalid);
        }
        let family = Uuid::new_v4();
        let device = Uuid::new_v4();
        let credential = secret("vrd_");
        tx.create_device(&InitialDevice {
            family,
            device,
            token_hash: hash(&credential, "vrd_")?,
        })?;
        tx.commit()?;
        Ok((family, device, credential))
    }
    pub fn phone_code(&mut self) -> Result<String, Error> {
        let tx = self.repository.begin()?;
        let minted = super::pairing::mint_phone_pairing(tx.as_ref())?;
        tx.commit()?;
        Ok(minted.code)
    }
    pub fn pair_phone(&mut self, code: &str) -> Result<PairedPhone, Error> {
        let tx = self.repository.begin()?;
        let hashed = hash(code, "vfp_")?;
        let family = tx.pairing_family(&hashed, time())?;
        // A family at the cap gives up its least recently used sessions to make room,
        // which is also what frees their relay channels: a channel is reclaimed when
        // its phone is revoked or lapses, so without this an abandoned session held one
        // for a whole window and a household could reach the channel limit by
        // reinstalling the app.
        let live = tx.phones(family)?;
        for phone in live.iter().rev().take(session::crowded_out(live.len())) {
            tx.revoke_phone(family, phone.id)?;
        }
        let token = secret("vps_");
        let expires = Utc::now() + chrono::Duration::milliseconds(session::LIFETIME_MS);
        tx.save_phone(&PhoneSession {
            id: Uuid::new_v4(),
            family,
            token_hash: hash(&token, "vps_")?,
            expires: expires.timestamp_millis(),
        })?;
        tx.consume_pairing(&hashed)?;
        tx.commit()?;
        Ok(PairedPhone {
            token,
            family,
            expires_at: expires,
        })
    }
    pub fn phones(&mut self) -> Result<Vec<crate::application::models::PhoneSummary>, Error> {
        let tx = self.repository.begin()?;
        let phones = tx.all_phones()?;
        tx.commit()?;
        Ok(phones)
    }
    pub fn revoke_phone(&mut self, phone: Uuid) -> Result<(), Error> {
        let tx = self.repository.begin()?;
        tx.revoke_any_phone(phone)?;
        tx.commit()
    }
    pub fn revoke_phones(&mut self) -> Result<(), Error> {
        let tx = self.repository.begin()?;
        tx.revoke_all_authority()?;
        tx.commit()
    }
    #[cfg(feature = "remote-relay")]
    pub fn relay_code(&mut self) -> Result<String, Error> {
        let tx = self.repository.begin()?;
        let ids = tx.invitation_devices()?;
        if ids.len() != 1 {
            return Err(Error::Invalid);
        }
        let device = tx.device(ids[0])?;
        if !device.muted {
            return Err(Error::Invalid);
        }
        let minted = super::pairing::mint_relay_invitation(tx.as_ref(), device.id)?;
        tx.commit()?;
        Ok(minted.code)
    }
}
