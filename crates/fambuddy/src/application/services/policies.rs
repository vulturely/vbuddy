//! Application policy shared by repository-port compatibility operations.
use super::{
    contracts::{Settings, View},
    models::*,
    repository::*,
};
use crate::domain::{
    conversation::{self, Exchange},
    policy::{Scope, Stage},
    Error,
};
use chrono::Utc;
use uuid::Uuid;

pub(in crate::application) fn insert_turn<R: TurnRepository + ?Sized>(
    repository: &R,
    record: NewTurn<'_>,
) -> Result<(), Error> {
    if repository.pending_turn_count(record.turn.scope().device)? >= 8 {
        return Err(Error::Invalid);
    }
    repository.store_turn(record)
}
pub(in crate::application) fn views<R: TurnRepository + ?Sized>(
    repository: &R,
    device: &Device,
    viewer: Uuid,
) -> Result<Vec<View>, Error> {
    repository
        .turn_entries(device)?
        .into_iter()
        .map(|(id, destination)| {
            let turn = repository.load(device, id)?;
            let review = turn.review(turn.scope(), Utc::now()).ok();
            let awaiting = turn.awaiting_question();
            // Only the approving parent's device answers here, with the conversation so far;
            // other parents see the question without it.
            let answering = turn.stage() == Stage::AwaitingAnswer
                && awaiting.is_some()
                && repository.turn_actor(device.id, id)?.as_deref()
                    == Some(viewer.to_string().as_str());
            let history = if answering {
                conversation(repository, turn.scope(), true)?
            } else {
                Vec::new()
            };
            let question = if turn.stage() == Stage::QuestionPending {
                String::new()
            } else {
                turn.question().to_owned()
            };
            Ok(View {
                scope: turn.scope().clone(),
                stage: turn.stage(),
                text: review
                    .as_ref()
                    .map(|r| r.text)
                    .or(awaiting)
                    .or_else(|| turn.approved_answer())
                    .unwrap_or_default()
                    .to_owned(),
                review: review.map(|r| r.id),
                expires_at: turn.expires_at(),
                destination,
                origin: turn.origin().clone(),
                answered_by: turn.answered_by(),
                question,
                history,
            })
        })
        .collect()
}
/// The earlier exchanges of this turn's conversation that may be sent with it: the same
/// device and known speaker, approved for the same destination revision, within the window
/// and limits of `domain::conversation`. A request going `away` from the device gets only
/// exchanges whose questions already went to that destination.
pub(in crate::application) fn conversation<R: TurnRepository + ?Sized>(
    repository: &R,
    scope: &Scope,
    away: bool,
) -> Result<Vec<Exchange>, Error> {
    let Some(speaker) = conversation::speaker(scope.speaker) else {
        return Ok(Vec::new());
    };
    let since = Utc::now() - chrono::Duration::minutes(conversation::WINDOW_MINUTES);
    Ok(conversation::bounded(repository.exchanges(
        &ExchangeQuery {
            device: scope.device,
            speaker,
            revision: scope.destination_revision,
            away_only: away,
            since: since.timestamp_millis(),
            limit: conversation::MAX_EXCHANGES,
        },
    )?))
}
pub(in crate::application) fn configure<R: DeviceRepository + ?Sized>(
    repository: &R,
    settings: &Settings,
) -> Result<(), Error> {
    repository.store_settings(settings)?;
    if settings.muted {
        repository.cancel_device_activity(settings.device)?;
    }
    Ok(())
}
pub(in crate::application) fn configure_camera<R: DeviceRepository + ?Sized>(
    repository: &R,
    device: Uuid,
    enabled: bool,
) -> Result<(), Error> {
    repository.store_camera(device, enabled)?;
    if !enabled {
        repository.remove_video_talks(device)?;
    }
    Ok(())
}
pub(in crate::application) fn revoke<R: DeviceRepository + ?Sized>(
    repository: &R,
    device: Uuid,
) -> Result<(), Error> {
    repository.store_revoked_device(device)?;
    repository.cancel_device_activity(device)
}
pub(in crate::application) fn active_talk<R: TalkRepository + ?Sized>(
    repository: &R,
    device: &Device,
) -> Result<Option<Uuid>, Error> {
    if device.muted {
        return Ok(None);
    }
    match repository.current_talk(device.id)? {
        Some(talk)
            if (!talk.video || device.camera_enabled)
                && repository.parent_alive(&talk.owner, device.family)? =>
        {
            Ok(Some(talk.session))
        }
        _ => Ok(None),
    }
}
pub(in crate::application) fn save_provider<R: ProviderRepository + ?Sized>(
    repository: &R,
    device: &Device,
    provider: &ProviderConfig,
) -> Result<(), Error> {
    // Changing provider cancels in-flight turns so no answer crosses providers.
    repository.store_provider(device, provider)?;
    repository.cancel_provider_turns(device.id)
}
pub(in crate::application) fn consume_invitation<
    R: super::onboarding_store::OnboardingRepository + ?Sized,
>(
    repository: &R,
    id: Uuid,
    request_hash: &str,
    response: &[u8],
) -> Result<(), Error> {
    if request_hash.len() != 64
        || !request_hash.bytes().all(|b| b.is_ascii_hexdigit())
        || response.is_empty()
        || response.len() > 100_000
    {
        return Err(Error::Invalid);
    }
    if repository.store_invitation_response(id, request_hash, response)? {
        return Ok(());
    }
    let current = repository.invitation(id)?;
    if current.request_hash.as_deref() == Some(request_hash)
        && current.response.as_deref() == Some(response)
    {
        return Ok(());
    }
    Err(Error::Forbidden)
}
pub(in crate::application) fn add_endpoint_grant<
    R: super::onboarding_store::OnboardingRepository + ?Sized,
>(
    repository: &R,
    grant: &super::onboarding_store::EndpointGrant,
) -> Result<(), Error> {
    if grant.parent.is_nil() || repository.endpoint_count(grant.device)? >= 8 {
        return Err(Error::Invalid);
    }
    repository.store_endpoint_grant(grant)
}
#[cfg(feature = "remote-relay")]
pub(in crate::application) fn insert_remote<R: super::remote_store::RemoteRepository + ?Sized>(
    repository: &R,
    channel: &super::remote_store::RemoteChannel,
) -> Result<(), Error> {
    if repository.remote_count()? >= 8 {
        return Err(Error::Invalid);
    }
    repository.store_remote(channel)
}

pub(in crate::application) fn start_talk<R: TalkRepository + ?Sized>(
    repository: &R,
    lease: &TalkLease,
) -> Result<(), Error> {
    repository.insert_talk(lease, super::credentials::time() + 15_000)
}
pub(in crate::application) fn renew_talk<R: TalkRepository + ?Sized>(
    repository: &R,
    lease: &TalkLease,
) -> Result<(), Error> {
    let now = super::credentials::time();
    repository.extend_talk(lease, now + 15_000, now)
}

pub(in crate::application) fn load_turn<R: TurnRepository + ?Sized>(
    repository: &R,
    device: &Device,
    id: Uuid,
) -> Result<crate::domain::policy::Turn, Error> {
    let turn = repository.load_record(device, id)?;
    if turn.scope().device != device.id
        || turn.scope().family != device.family
        || turn.scope().turn != id
    {
        return Err(Error::Forbidden);
    }
    Ok(turn)
}

pub(in crate::application) fn resolve_setup<
    R: super::onboarding_store::OnboardingRepository + ?Sized,
>(
    repository: &R,
    channel: Uuid,
    confirmed: bool,
) -> Result<(), Error> {
    if !repository.endpoint_channel(channel)? {
        return Err(Error::Forbidden);
    }
    let parent = repository.setup_parent(channel)?;
    repository.remove_channel_invitations(channel)?;
    if !confirmed {
        repository.logout(parent)?;
    }
    Ok(())
}
pub(in crate::application) fn confirm_setup<
    R: super::onboarding_store::OnboardingRepository + ?Sized,
>(
    repository: &R,
    invite: Uuid,
) -> Result<(), Error> {
    if !repository.remove_pending_setup(invite)? {
        return Err(Error::Forbidden);
    }
    repository.remove_invitation(invite)
}

#[cfg(feature = "remote-relay")]
pub(in crate::application) fn save_remote<R: super::remote_store::RemoteRepository + ?Sized>(
    repository: &R,
    channel: Uuid,
    session: &crate::relay::Session,
) -> Result<(), Error> {
    if channel != session.binding.channel {
        return Err(Error::Invalid);
    }
    if !repository.store_remote_state(channel, session)? {
        return Err(Error::Invalid);
    }
    Ok(())
}
