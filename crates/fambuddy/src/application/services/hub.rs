use super::{audio::Audio, contracts::PairedPhone, provider::Provider, repository::Repository};
#[cfg(feature = "remote-relay")]
use crate::application::ports::clock::ClockSync;
use crate::domain::Error;
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct Hub {
    pub(super) repository: Arc<Mutex<Box<dyn Repository>>>,
    pub(super) provider: Arc<dyn Provider>,
    pub(super) audio: Audio,
    pub(super) media_urls: Vec<String>,
    pub(super) signals: super::signaling::Signaling,
    pub(super) captions: super::captions::Captions,
    pub(super) licenses: Arc<crate::domain::license::Authority>,
    /// The on-device AI, where the installer set one up.
    pub(super) local: Option<super::local_ai::LocalAiState>,
    /// A Buddy, or a headless Sibling, as the installer set it up.
    pub(super) role: crate::domain::buddy::Role,
    /// The fingerprint of the certificate the transport serves, for a parent app that
    /// has to trust a certificate no public root signed.
    certificate: Option<String>,
    changes: tokio::sync::watch::Sender<u64>,
    #[cfg(feature = "remote-relay")]
    pub(super) relay_origin: Option<String>,
    #[cfg(feature = "remote-relay")]
    pub(super) notifier: Option<Arc<dyn crate::application::ports::approvals::ApprovalNotifier>>,
    /// Refuses to mint a setup code until a time source has corrected the clock.
    #[cfg(feature = "remote-relay")]
    pub(super) clock: Arc<dyn ClockSync>,
}

impl Hub {
    pub fn new(repository: impl Repository + 'static, provider: Arc<dyn Provider>) -> Self {
        Self {
            #[cfg(feature = "remote-relay")]
            relay_origin: None,
            #[cfg(feature = "remote-relay")]
            notifier: None,
            #[cfg(feature = "remote-relay")]
            clock: Arc::new(crate::application::ports::clock::AssumeSynchronized),
            repository: Arc::new(Mutex::new(Box::new(repository))),
            provider,
            audio: Audio::default(),
            signals: super::signaling::Signaling::default(),
            captions: super::captions::Captions::default(),
            licenses: Arc::new(crate::domain::license::Authority::sap()),
            local: None,
            role: crate::domain::buddy::Role::Buddy,
            certificate: None,
            media_urls: Vec::new(),
            changes: tokio::sync::watch::channel(0).0,
        }
    }

    pub fn with_media_urls(mut self, urls: Vec<String>) -> Self {
        self.media_urls = urls;
        self
    }

    /// Takes the served certificate's fingerprint from the same PEM the transport is
    /// configured with, so what a parent is told to pin cannot drift from what it meets.
    pub fn with_certificate(mut self, pem: &[u8]) -> Self {
        self.certificate = crate::domain::certificate::fingerprint(pem);
        self
    }

    /// What a parent app pins for this hub, where a certificate was configured.
    pub fn certificate_fingerprint(&self) -> Option<&str> {
        self.certificate.as_deref()
    }

    /// A Sibling refuses everything that needs a microphone, speaker, camera or screen.
    pub fn with_role(mut self, role: crate::domain::buddy::Role) -> Self {
        self.role = role;
        self
    }

    /// Wires the platform's clock-synchronization source. Composition supplies
    /// `storage::files::clock::SystemdClockSync`; the default assumes corrected.
    #[cfg(feature = "remote-relay")]
    pub fn with_clock_sync(mut self, clock: Arc<dyn ClockSync>) -> Self {
        self.clock = clock;
        self
    }

    /// Refuses a command that needs the Buddy's agent and hardware on a Sibling.
    pub(super) fn require_buddy(&self) -> Result<(), Error> {
        if self.role == crate::domain::buddy::Role::Sibling {
            return Err(Error::Sibling);
        }
        Ok(())
    }

    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub(super) fn changed(&self) {
        self.changes
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub async fn pair_phone(&self, code: &str) -> Result<PairedPhone, Error> {
        super::administration::Administration::new(self.repository.lock().await.as_mut())
            .pair_phone(code)
    }

    pub async fn retain(&self) -> Result<(), Error> {
        self.audio.prune();
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        transaction.prune()?;
        transaction.commit()
    }
}

impl Hub {
    pub async fn initialize(&self) -> Result<(uuid::Uuid, uuid::Uuid, String), Error> {
        super::administration::Administration::new(self.repository.lock().await.as_mut())
            .initialize()
    }
    pub async fn phone_code(&self) -> Result<String, Error> {
        super::administration::Administration::new(self.repository.lock().await.as_mut())
            .phone_code()
    }
    pub async fn enroll(
        &self,
        device: uuid::Uuid,
        samples: Vec<Vec<f64>>,
    ) -> Result<uuid::Uuid, Error> {
        super::administration::Administration::new(self.repository.lock().await.as_mut())
            .enroll(device, samples)
    }
    pub async fn phones(&self) -> Result<Vec<crate::application::models::PhoneSummary>, Error> {
        super::administration::Administration::new(self.repository.lock().await.as_mut()).phones()
    }
    /// Ends one phone's session, leaving the rest of the family signed in.
    pub async fn revoke_phone(&self, phone: uuid::Uuid) -> Result<(), Error> {
        super::administration::Administration::new(self.repository.lock().await.as_mut())
            .revoke_phone(phone)?;
        self.changed();
        Ok(())
    }
    pub async fn revoke_phones(&self) -> Result<(), Error> {
        super::administration::Administration::new(self.repository.lock().await.as_mut())
            .revoke_phones()?;
        self.changed();
        Ok(())
    }
    /// A setup code for away-from-home access; the device needs a license with Remote access.
    #[cfg(feature = "remote-relay")]
    pub async fn relay_code(&self) -> Result<String, Error> {
        // Checked before the license: license validity is judged against this same
        // clock, so an uncorrected one would answer that question wrongly too.
        if !self.clock.synchronized() {
            return Err(Error::ClockNotReady);
        }
        let mut repository = self.repository.lock().await;
        {
            let transaction = repository.begin()?;
            for device in transaction.invitation_devices()? {
                let device = transaction.device(device)?;
                self.require(&device, crate::domain::license::Feature::RemoteAccess)?;
            }
            transaction.commit()?;
        }
        super::administration::Administration::new(repository.as_mut()).relay_code()
    }
}
