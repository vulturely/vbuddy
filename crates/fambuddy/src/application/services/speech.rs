//! Which words a device may have spoken in the family server's voice: its current approved
//! answer or a fixed cue, never arbitrary text.
use super::{remote_store::RemoteChannel, Hub};
use crate::domain::Error;
use uuid::Uuid;

/// The longest answer a device speaks, as on the device itself.
const MAX_SPEECH_BYTES: usize = 8_000;

pub enum Speech {
    /// The answer whose playback this device currently holds.
    Answer {
        turn: Uuid,
        text: String,
    },
    Paired,
    Listening,
}

/// Text cleared for the server voice, and the device's own channels to ask through.
pub struct ServerSpeech {
    pub text: String,
    pub channels: Vec<RemoteChannel>,
}

impl Hub {
    pub async fn speech(&self, token: &str, speech: Speech) -> Result<ServerSpeech, Error> {
        let device = {
            let mut repository = self.repository.lock().await;
            let transaction = repository.begin()?;
            let device = transaction.authenticate_device(token)?;
            self.require_buddy()?;
            if device.muted || transaction.active_talk(&device)?.is_some() {
                return Err(Error::Invalid);
            }
            if let Speech::Answer { turn, .. } = &speech {
                let Some(actor) = transaction.playback_actor(device.id, *turn)? else {
                    return Err(Error::Forbidden);
                };
                if !transaction.parent_alive(&actor, device.family)? {
                    return Err(Error::Forbidden);
                }
            }
            transaction.commit()?;
            device
        };
        let text = match speech {
            Speech::Answer { text, .. }
                if !text.trim().is_empty() && text.len() <= MAX_SPEECH_BYTES =>
            {
                text
            }
            Speech::Answer { .. } => return Err(Error::Invalid),
            Speech::Paired => "I am paired".into(),
            Speech::Listening => "I am listening now".into(),
        };
        let channels = self
            .remote_channels()
            .await?
            .into_iter()
            .filter(|channel| channel.session.binding.device == device.id)
            .collect();
        Ok(ServerSpeech { text, channels })
    }
}
