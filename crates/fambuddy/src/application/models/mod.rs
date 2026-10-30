use crate::domain::{
    license::{Feature, License},
    policy::Turn,
    AiConfig,
};
use uuid::Uuid;

pub struct Parent {
    pub id: Uuid,
    pub family: Uuid,
    pub device: Option<Uuid>,
}

pub struct Device {
    pub id: Uuid,
    pub family: Uuid,
    pub wake_word: String,
    pub muted: bool,
    pub camera_enabled: bool,
    pub captions_enabled: bool,
    pub screen_pin_set: bool,
    pub updates: crate::domain::updates::Updates,
    /// The installed SAP license token. Stays on the hub: outputs carry only its status.
    pub license_token: Option<String>,
    /// The parent's AI mode; unspecified until one is chosen.
    pub ai_mode: crate::domain::local_ai::AiMode,
    /// A provider is configured for the device (its own, or the family's).
    pub provider_configured: bool,
}

/// A stored screen PIN hash and the guessing state that goes with it.
pub struct ScreenPinRecord {
    pub hash: String,
    pub attempts: crate::domain::screen_pin::Attempts,
}

pub struct ProviderConfig {
    pub revision: Uuid,
    pub config: AiConfig,
    pub destination: String,
}

pub struct NewTurn<'a> {
    pub turn: &'a Turn,
    pub destination: &'a str,
    pub actor: Option<Uuid>,
}

pub struct ActiveTalk {
    pub session: Uuid,
    pub owner: String,
    pub video: bool,
}

pub struct TalkLease {
    pub video: bool,
    pub device: Uuid,
    pub session: Uuid,
    pub owner: Uuid,
}

pub struct PlaybackClaim {
    pub turn: Uuid,
    pub actor: String,
}

impl Device {
    /// The device's settings with its license status as of now. The camera reads as off
    /// while the license does not include Live camera; the parent's choice is kept. The
    /// AI mode is the one in effect.
    pub fn settings(&self, license: License) -> super::contracts::Settings {
        super::contracts::Settings {
            device: self.id,
            wake_word: self.wake_word.clone(),
            muted: self.muted,
            camera_enabled: self.camera_enabled && license.allows(Feature::LiveCamera),
            captions_enabled: self.captions_enabled,
            screen_pin_set: self.screen_pin_set,
            updates: self.updates.clone(),
            license,
            ai_mode: self.ai_mode.effective(self.provider_configured),
            // The hub knows whether its on-device AI runs; see `Hub::settings`.
            local_ai: false,
        }
    }
}

/// A turn waiting for a parent's approval, as the family server may hear of it: ids and
/// a kind only, never what was asked or answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApprovalNotice {
    pub device: Uuid,
    pub turn: Uuid,
    pub kind: crate::domain::policy::ApprovalKind,
}
impl ApprovalNotice {
    /// The notice for a turn that now waits for approval, if it does.
    pub fn pending(turn: &Turn) -> Option<Self> {
        turn.pending_approval().map(|kind| Self {
            device: turn.scope().device,
            turn: turn.scope().turn,
            kind,
        })
    }
}
