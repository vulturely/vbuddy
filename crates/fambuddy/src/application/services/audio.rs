//! PCM exists only in bounded transient memory on the home gateway.
use crate::domain::Error;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

struct Duplex {
    parent: VecDeque<(Instant, String)>,
    device: VecDeque<(Instant, String)>,
    touched: Instant,
}
#[derive(Clone, Default)]
pub struct Audio(Arc<Mutex<HashMap<Uuid, Duplex>>>);
impl Audio {
    pub fn exchange(
        &self,
        id: Uuid,
        parent: bool,
        pcm: Option<String>,
    ) -> Result<Vec<String>, Error> {
        if let Some(pcm) = &pcm {
            if pcm.len() > 5500 {
                return Err(Error::Invalid);
            }
            let bytes = STANDARD.decode(pcm).map_err(|_| Error::Invalid)?;
            if bytes.is_empty() || bytes.len() > 4096 || bytes.len() % 2 != 0 {
                return Err(Error::Invalid);
            }
        }
        let now = Instant::now();
        let mut all = self.0.lock().map_err(|_| Error::Storage)?;
        all.retain(|_, v| now.duration_since(v.touched) < Duration::from_secs(15));
        if all.len() >= 128 && !all.contains_key(&id) {
            return Err(Error::Invalid);
        }
        let queues = all.entry(id).or_insert_with(|| Duplex {
            parent: VecDeque::new(),
            device: VecDeque::new(),
            touched: now,
        });
        queues.touched = now;
        let (incoming, outgoing) = if parent {
            (&mut queues.parent, &mut queues.device)
        } else {
            (&mut queues.device, &mut queues.parent)
        };
        if let Some(pcm) = pcm {
            incoming.push_back((now, pcm));
        }
        while incoming.len() > 4 {
            incoming.pop_front();
        }
        Ok(outgoing
            .drain(..)
            .filter(|(at, _)| now.duration_since(*at) < Duration::from_secs(1))
            .map(|(_, pcm)| pcm)
            .collect())
    }
    pub fn prune(&self) {
        if let Ok(mut all) = self.0.lock() {
            let now = Instant::now();
            all.retain(|_, v| now.duration_since(v.touched) < Duration::from_secs(15));
            for queues in all.values_mut() {
                queues
                    .parent
                    .retain(|(at, _)| now.duration_since(*at) < Duration::from_secs(1));
                queues
                    .device
                    .retain(|(at, _)| now.duration_since(*at) < Duration::from_secs(1));
            }
        }
    }
    pub fn remove(&self, id: Uuid) {
        if let Ok(mut all) = self.0.lock() {
            all.remove(&id);
        }
    }
}
