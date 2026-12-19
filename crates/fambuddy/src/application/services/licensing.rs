//! Paid FamBuddy features follow the device's SAP license, checked at the moment of use.
//! Everything else works without a license.
use super::{contracts::Settings, models::Device, repository::Transaction, Hub};
use crate::domain::{
    license::{self, Feature, License},
    Error,
};
use chrono::Utc;
use uuid::Uuid;

impl Hub {
    /// Trusts licenses from another key instead of SAP's pinned FamBuddy key.
    #[cfg(test)]
    pub(crate) fn with_license_authority(mut self, authority: license::Authority) -> Self {
        self.licenses = std::sync::Arc::new(authority);
        self
    }

    /// What the device's license allows now.
    pub(super) fn license(&self, device: &Device) -> License {
        license::status(
            device.license_token.as_deref().unwrap_or_default(),
            &self.licenses,
            Utc::now().timestamp(),
        )
    }

    /// Refuses a paid feature the device's license does not include now.
    pub(super) fn require(&self, device: &Device, feature: Feature) -> Result<(), Error> {
        if self.license(device).allows(feature) {
            Ok(())
        } else {
            Err(Error::Unlicensed(feature))
        }
    }

    /// The device's settings and license status (never the token), and whether its
    /// on-device AI can answer now.
    pub(super) fn settings(&self, device: &Device) -> Settings {
        Settings {
            local_ai: self.local_ready(device),
            local_ai_status: self.local_status(device),
            role: self.role,
            ..device.settings(self.license(device))
        }
    }

    /// The device as paid features see it now: the camera is off without Live camera, so
    /// a video talk ends when the license does. The stored choice is kept.
    pub(super) fn licensed_device(&self, mut device: Device) -> Device {
        device.camera_enabled &= self.license(&device).allows(Feature::LiveCamera);
        device
    }

    /// Whether the device's license includes a paid feature now, for features such as
    /// on-device AI that ask before they start.
    pub async fn licensed(&self, device: Uuid, feature: Feature) -> Result<bool, Error> {
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let device = transaction.device(device)?;
        transaction.commit()?;
        Ok(self.license(&device).allows(feature))
    }

    /// Installs a verified license for the device, or removes it with an empty token.
    /// A license SAP's FamBuddy key did not sign, for another audience, or expired is
    /// refused and never stored.
    pub(super) fn install_license(
        &self,
        transaction: &dyn Transaction,
        device: &Device,
        token: &str,
    ) -> Result<(), Error> {
        let token = token.trim();
        if token.is_empty() {
            return transaction.store_license(device.id, None);
        }
        license::verify(token, &self.licenses, Utc::now().timestamp())?;
        transaction.store_license(device.id, Some(token))
    }
}
