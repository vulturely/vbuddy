//! What each device is saying now. Captions live only in memory and are never stored.
use super::{contracts::Caption, models::Device};
use chrono::{DateTime, Utc};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use uuid::Uuid;

struct Live {
    caption: Caption,
    expires_at: DateTime<Utc>,
}

#[derive(Clone, Default)]
pub(super) struct Captions(Arc<Mutex<HashMap<Uuid, Live>>>);

impl Captions {
    /// The device started speaking this claimed playback until it expires.
    pub(super) fn start(&self, caption: Caption, expires_at: DateTime<Utc>) {
        if let Ok(mut captions) = self.0.lock() {
            captions.insert(
                caption.device,
                Live {
                    caption,
                    expires_at,
                },
            );
        }
    }

    /// Removes the device's caption; true when one was shown.
    pub(super) fn clear(&self, device: Uuid) -> bool {
        self.0
            .lock()
            .is_ok_and(|mut captions| captions.remove(&device).is_some())
    }

    /// Removes the device's caption only while it still belongs to this turn.
    pub(super) fn finish(&self, device: Uuid, turn: Uuid) -> bool {
        self.0.lock().is_ok_and(|mut captions| {
            let current = captions
                .get(&device)
                .is_some_and(|live| live.caption.turn == turn);
            current && captions.remove(&device).is_some()
        })
    }

    /// Current captions of the given devices that show captions, dropping expired ones.
    pub(super) fn shown(&self, devices: &[Device]) -> Vec<Caption> {
        let Ok(mut captions) = self.0.lock() else {
            return Vec::new();
        };
        let now = Utc::now();
        captions.retain(|_, live| now < live.expires_at);
        devices
            .iter()
            .filter(|device| device.captions_enabled)
            .filter_map(|device| captions.get(&device.id))
            .map(|live| live.caption.clone())
            .collect()
    }
}

#[cfg(test)]
#[path = "../tests/captions.rs"]
mod tests;
