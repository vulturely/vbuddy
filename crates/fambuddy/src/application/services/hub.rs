use super::{audio::Audio, contracts::PairedPhone, provider::Provider, repository::Repository};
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
    changes: tokio::sync::watch::Sender<u64>,
    #[cfg(feature = "remote-relay")]
    pub(super) relay_origin: Option<String>,
    #[cfg(feature = "remote-relay")]
    pub(super) notifier: Option<Arc<dyn crate::application::ports::approvals::ApprovalNotifier>>,
}

impl Hub {
    pub fn new(repository: impl Repository + 'static, provider: Arc<dyn Provider>) -> Self {
        Self {
            #[cfg(feature = "remote-relay")]
            relay_origin: None,
            #[cfg(feature = "remote-relay")]
            notifier: None,
            repository: Arc::new(Mutex::new(Box::new(repository))),
            provider,
            audio: Audio::default(),
            signals: super::signaling::Signaling::default(),
            captions: super::captions::Captions::default(),
            licenses: Arc::new(crate::domain::license::Authority::sap()),
            local: None,
            media_urls: Vec::new(),
            changes: tokio::sync::watch::channel(0).0,
        }
    }

    pub fn with_media_urls(mut self, urls: Vec<String>) -> Self {
        self.media_urls = urls;
        self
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
    pub async fn revoke_phones(&self) -> Result<(), Error> {
        super::administration::Administration::new(self.repository.lock().await.as_mut())
            .revoke_phones()?;
        self.changed();
        Ok(())
    }
    /// A setup code for away-from-home access; the device needs a license with Remote access.
    #[cfg(feature = "remote-relay")]
    pub async fn relay_code(&self) -> Result<String, Error> {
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
