//! Application-owned persistence port. No SQL or transport types cross this boundary.
use super::{contracts::*, models::*};
use crate::domain::{policy::Turn, Error};
use uuid::Uuid;

pub trait Repository: Send {
    fn begin(&mut self) -> Result<Box<dyn Transaction + '_>, Error>;
    /// Compatibility entry point; implementations delegate to the administration service.
    fn pair_phone(&mut self, code: &str) -> Result<PairedPhone, Error>;
}

pub trait IdentityRepository {
    fn parent(&self, token: &str) -> Result<Parent, Error>;
    fn logout(&self, parent: Uuid) -> Result<(), Error>;
    fn parent_alive(&self, actor: &str, family: Uuid) -> Result<bool, Error>;
}

pub trait DeviceRepository {
    fn devices(&self, family: Uuid) -> Result<Vec<Device>, Error>;
    fn device(&self, id: Uuid) -> Result<Device, Error>;
    fn authenticate_device(&self, token: &str) -> Result<Device, Error>;
    fn store_camera(&self, device: Uuid, enabled: bool) -> Result<(), Error>;
    fn store_captions(&self, device: Uuid, enabled: bool) -> Result<(), Error>;
    /// Stores a PIN hash, or removes the PIN with `None`. Either resets failures and locks.
    fn store_screen_pin(&self, device: Uuid, hash: Option<&str>) -> Result<(), Error>;
    fn screen_pin(&self, device: Uuid) -> Result<Option<ScreenPinRecord>, Error>;
    fn store_screen_pin_attempts(
        &self,
        device: Uuid,
        attempts: &crate::domain::screen_pin::Attempts,
    ) -> Result<(), Error>;
    /// Saves the update switch, the last report and a pending "update now" together.
    fn store_updates(
        &self,
        device: Uuid,
        updates: &crate::domain::updates::Updates,
    ) -> Result<(), Error>;
    /// Stores a verified license token, or removes the license with `None`.
    fn store_license(&self, device: Uuid, token: Option<&str>) -> Result<(), Error>;
    fn remove_video_talks(&self, device: Uuid) -> Result<(), Error>;
    /// Stores the parent's AI mode; unspecified returns to the default.
    fn store_ai_mode(
        &self,
        device: Uuid,
        mode: crate::domain::local_ai::AiMode,
    ) -> Result<(), Error>;
    fn store_settings(&self, settings: &Settings) -> Result<(), Error>;
    fn store_revoked_device(&self, id: Uuid) -> Result<(), Error>;
    fn cancel_device_activity(&self, id: Uuid) -> Result<(), Error>;
    fn configure_camera(&self, device: Uuid, enabled: bool) -> Result<(), Error> {
        super::policies::configure_camera(self, device, enabled)
    }
    fn configure(&self, settings: &Settings) -> Result<(), Error> {
        super::policies::configure(self, settings)
    }
    fn revoke_device(&self, id: Uuid) -> Result<(), Error> {
        super::policies::revoke(self, id)
    }
    fn voices(&self, device: Uuid) -> Result<Vec<Speaker>, Error>;
    fn enrolled(&self, device: Uuid, speaker: Uuid) -> Result<bool, Error>;
    /// Every voice enrolled on the device and its label; unlabelled ones have no name or role.
    fn voice_labels(&self, device: Uuid) -> Result<Vec<VoiceLabel>, Error>;
    /// Labels a voice enrolled on this device; any other speaker is refused.
    fn store_voice_label(
        &self,
        device: Uuid,
        speaker: Uuid,
        label: &crate::domain::asker::VoiceLabel,
    ) -> Result<(), Error>;
}

pub trait TurnRepository {
    fn load_record(&self, device: &Device, turn: Uuid) -> Result<Turn, Error>;
    fn load(&self, device: &Device, turn: Uuid) -> Result<Turn, Error> {
        super::policies::load_turn(self, device, turn)
    }
    fn save(&self, turn: &Turn, actor: Option<Uuid>) -> Result<(), Error>;
    fn pending_turn_count(&self, device: Uuid) -> Result<i64, Error>;
    fn store_turn(&self, record: NewTurn<'_>) -> Result<(), Error>;
    fn insert(&self, record: NewTurn<'_>) -> Result<(), Error> {
        super::policies::insert_turn(self, record)
    }
    fn cancel(&self, turn: Uuid) -> Result<(), Error>;
    fn turn_entries(&self, device: &Device) -> Result<Vec<(Uuid, String)>, Error>;
    fn views(&self, device: &Device) -> Result<Vec<View>, Error> {
        super::policies::views(self, device)
    }
    fn approved_playback(&self, device: Uuid) -> Result<Option<PlaybackClaim>, Error>;
    fn active_playback(&self, device: Uuid) -> Result<Option<PlaybackClaim>, Error>;
    fn playback_actor(&self, device: Uuid, turn: Uuid) -> Result<Option<String>, Error>;
    /// The parent who last approved this open turn.
    fn turn_actor(&self, device: Uuid, turn: Uuid) -> Result<Option<String>, Error>;
    fn complete(&self, device: Uuid, turn: Uuid) -> Result<(), Error>;
}

pub trait ProviderRepository {
    fn provider(&self, device: &Device, revision: Option<Uuid>) -> Result<ProviderConfig, Error>;
    fn device_provider(&self, device: Uuid) -> Result<Option<crate::domain::AiConfig>, Error>;
    fn store_provider(&self, device: &Device, provider: &ProviderConfig) -> Result<(), Error>;
    fn cancel_provider_turns(&self, device: Uuid) -> Result<(), Error>;
    fn save_provider(&self, device: &Device, provider: &ProviderConfig) -> Result<(), Error> {
        super::policies::save_provider(self, device, provider)
    }
}

pub trait TalkRepository: IdentityRepository {
    fn current_talk(&self, device: Uuid) -> Result<Option<ActiveTalk>, Error>;
    fn active_talk(&self, device: &Device) -> Result<Option<Uuid>, Error> {
        super::policies::active_talk(self, device)
    }
    fn insert_talk(&self, lease: &TalkLease, expires: i64) -> Result<(), Error>;
    fn extend_talk(&self, lease: &TalkLease, expires: i64, now: i64) -> Result<(), Error>;
    fn start_talk(&self, lease: &TalkLease) -> Result<(), Error> {
        super::policies::start_talk(self, lease)
    }
    fn renew_talk(&self, lease: &TalkLease) -> Result<(), Error> {
        super::policies::renew_talk(self, lease)
    }
    fn stop_talk(&self, lease: &TalkLease) -> Result<(), Error>;
}

/// Dropping an uncommitted transaction must roll back every database mutation.
pub trait Transaction:
    super::admin_store::AdministrationRepository
    + IdentityRepository
    + DeviceRepository
    + TurnRepository
    + ProviderRepository
    + TalkRepository
    + super::remote_store::RemoteRepository
    + super::onboarding_store::OnboardingRepository
{
    fn commit(self: Box<Self>) -> Result<(), Error>;
    fn prune(&self) -> Result<(), Error>;
}
