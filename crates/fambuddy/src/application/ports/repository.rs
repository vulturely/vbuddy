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
    /// Moves a paired parent's idle timeout out to `expires`. Whether and when
    /// to do so is `domain::session`'s decision, not the store's.
    fn renew_parent(&self, parent: Uuid, expires: i64) -> Result<(), Error>;
    fn logout(&self, parent: Uuid) -> Result<(), Error>;
    fn parent_alive(&self, actor: &str, family: Uuid) -> Result<bool, Error>;
    /// The family's live phone sessions, most recently used first.
    fn phones(&self, family: Uuid) -> Result<Vec<PhoneSummary>, Error>;
    /// Ends one phone's session. Refuses a session outside this family, so that a
    /// guessed identifier cannot reach another household.
    fn revoke_phone(&self, family: Uuid, phone: Uuid) -> Result<(), Error>;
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
    /// The device's screen as last reported, and a parent's change waiting for it.
    fn store_screen(
        &self,
        device: Uuid,
        screen: &crate::domain::screen::Screen,
    ) -> Result<(), Error>;
    /// Forgets a voice enrolled on this device; any other speaker is refused.
    fn remove_voice(&self, device: Uuid, speaker: Uuid) -> Result<(), Error>;
    /// Stores a parent's enrollment request and how far it got.
    fn store_enrollment(
        &self,
        device: Uuid,
        enrollment: &crate::domain::enrollment::Enrollment,
    ) -> Result<(), Error>;
    /// Stores the parent's name for the device, already checked.
    fn rename(&self, device: Uuid, name: &str) -> Result<(), Error>;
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
    /// What `viewer` sees of the device's open turns.
    fn views(&self, device: &Device, viewer: Uuid) -> Result<Vec<View>, Error> {
        super::policies::views(self, device, viewer)
    }
    fn approved_playback(&self, device: Uuid) -> Result<Option<PlaybackClaim>, Error>;
    fn active_playback(&self, device: Uuid) -> Result<Option<PlaybackClaim>, Error>;
    fn playback_actor(&self, device: Uuid, turn: Uuid) -> Result<Option<String>, Error>;
    /// The parent who last approved this open turn.
    fn turn_actor(&self, device: Uuid, turn: Uuid) -> Result<Option<String>, Error>;
    fn complete(&self, device: Uuid, turn: Uuid) -> Result<(), Error>;
    /// Keeps an approved exchange of a speaker's conversation on this device.
    fn store_exchange(&self, record: NewExchange<'_>) -> Result<(), Error>;
    /// Up to `query.limit` matching exchanges kept at or after `query.since`
    /// (milliseconds), newest first.
    fn exchanges(
        &self,
        query: &ExchangeQuery,
    ) -> Result<Vec<crate::domain::conversation::Exchange>, Error>;
    /// The conversation a turn may be sent with to the on-device AI (`away` false) or to an
    /// AI away from the device (`away` true); see `domain::conversation`.
    fn conversation(
        &self,
        scope: &crate::domain::policy::Scope,
        away: bool,
    ) -> Result<Vec<crate::domain::conversation::Exchange>, Error> {
        super::policies::conversation(self, scope, away)
    }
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
