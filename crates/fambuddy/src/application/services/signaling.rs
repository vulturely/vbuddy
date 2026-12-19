//! Ephemeral SDP only. Media never enters the gateway or database.
use super::{
    contracts::{ParentCommand, TalkDescription},
    Hub,
};
use crate::domain::{license::Feature, Error};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

struct Signal {
    owner: Uuid,
    offer: String,
    options: super::media::MediaOptions,
    answer: Option<String>,
    touched: Instant,
}
#[derive(Clone, Default)]
pub(super) struct Signaling(Arc<Mutex<HashMap<Uuid, Signal>>>);

fn validate(sdp: &str, video: bool) -> Result<(), Error> {
    if sdp.len() > 12000
        || !sdp.starts_with("v=0")
        || !sdp.lines().any(|line| line.starts_with("m=audio "))
        || sdp.lines().any(|line| {
            line.starts_with("m=")
                && !line.starts_with("m=audio ")
                && !(video && line.starts_with("m=video "))
        })
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

impl Signaling {
    pub(super) fn offer(&self, session: Uuid) -> Option<TalkDescription> {
        let signals = self.0.lock().ok()?;
        let signal = signals.get(&session)?;
        (signal.touched.elapsed() < Duration::from_secs(15)).then(|| TalkDescription {
            session,
            sdp: signal.offer.clone(),
            video: signal.options.video,
            ice_servers: signal.options.ice_servers.clone(),
        })
    }
    pub(super) fn answer(&self, session: Uuid, answer: String) -> Result<(), Error> {
        let mut signals = self.0.lock().map_err(|_| Error::Storage)?;
        let signal = signals.get_mut(&session).ok_or(Error::Forbidden)?;
        validate(&answer, signal.options.video)?;
        if signal.answer.is_some() || signal.touched.elapsed() >= Duration::from_secs(15) {
            return Err(Error::Forbidden);
        }
        signal.answer = Some(answer);
        Ok(())
    }
    pub(super) fn remove(&self, session: Uuid) {
        if let Ok(mut signals) = self.0.lock() {
            signals.remove(&session);
        }
    }
}
impl Hub {
    pub async fn open_talk(&self, token: &str, device: Uuid, offer: String) -> Result<Uuid, Error> {
        self.open_media(token, device, offer, super::media::MediaOptions::default())
            .await
    }
    pub async fn open_media(
        &self,
        token: &str,
        device: Uuid,
        offer: String,
        options: super::media::MediaOptions,
    ) -> Result<Uuid, Error> {
        // No live talk or camera on a Sibling.
        self.require_buddy()?;
        validate(&offer, options.video)?;
        options.validate(&self.media_urls)?;
        let session = Uuid::new_v4();
        let owner = {
            let mut repository = self.repository.lock().await;
            let tx = repository.begin()?;
            let parent = tx.parent(token)?;
            let device = tx.device(device)?;
            if device.family != parent.family || parent.device.is_some_and(|id| id != device.id) {
                return Err(Error::Forbidden);
            }
            // Audio-only live talk is free; video needs Live camera.
            if options.video {
                self.require(&device, Feature::LiveCamera)?;
            }
            if device.muted || (options.video && !device.camera_enabled) {
                return Err(Error::Forbidden);
            }
            tx.prune()?;
            tx.start_talk(&super::models::TalkLease {
                device: device.id,
                session,
                owner: parent.id,
                video: options.video,
            })?;
            tx.commit()?;
            parent.id
        };
        self.captions.clear(device);
        {
            let mut signals = self.signals.0.lock().map_err(|_| Error::Storage)?;
            signals.retain(|_, signal| signal.touched.elapsed() < Duration::from_secs(15));
            signals.insert(
                session,
                Signal {
                    owner,
                    offer,
                    options,
                    answer: None,
                    touched: Instant::now(),
                },
            );
        }
        self.changed();
        Ok(session)
    }
    pub async fn talk_answer(
        &self,
        token: &str,
        device: Uuid,
        session: Uuid,
    ) -> Result<Option<String>, Error> {
        self.parent(
            token,
            ParentCommand::Talk {
                device,
                session,
                pcm: None,
            },
        )
        .await?;
        let mut signals = self.signals.0.lock().map_err(|_| Error::Storage)?;
        let signal = signals.get_mut(&session).ok_or(Error::Forbidden)?;
        signal.touched = Instant::now();
        Ok(signal.answer.clone())
    }
    pub async fn peek_media_answer(
        &self,
        token: &str,
        device: Uuid,
        session: Uuid,
    ) -> Result<Option<String>, Error> {
        let mut repository = self.repository.lock().await;
        let tx = repository.begin()?;
        let parent = tx.parent(token)?;
        let device = self.licensed_device(tx.device(device)?);
        if device.family != parent.family
            || parent.device.is_some_and(|id| id != device.id)
            || tx.active_talk(&device)? != Some(session)
        {
            return Err(Error::Forbidden);
        }
        tx.commit()?;
        let signals = self.signals.0.lock().map_err(|_| Error::Storage)?;
        let signal = signals.get(&session).ok_or(Error::Forbidden)?;
        if signal.owner != parent.id || signal.touched.elapsed() >= Duration::from_secs(15) {
            return Err(Error::Forbidden);
        }
        Ok(signal.answer.clone())
    }
    pub async fn close_talk(&self, token: &str, device: Uuid, session: Uuid) {
        let _ = self
            .parent(token, ParentCommand::StopTalk { device, session })
            .await;
    }
}
