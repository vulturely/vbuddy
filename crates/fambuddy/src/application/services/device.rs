use super::{
    contracts::*,
    models::{ApprovalNotice, Device, NewTurn},
    reading::{Request, READ_DESTINATION},
    repository::Transaction,
    Hub,
};
use crate::domain::{
    asker::{self, Origin},
    policy::{Scope, Turn},
    screen_pin, Error,
};
use chrono::Utc;
use uuid::Uuid;

impl Hub {
    pub async fn device(&self, token: &str, command: DeviceCommand) -> Result<Output, Error> {
        let mutating = matches!(
            command,
            DeviceCommand::Submit { .. }
                | DeviceCommand::Read { .. }
                | DeviceCommand::Complete { .. }
                | DeviceCommand::ReportVersions { .. }
        );
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let device = self.licensed_device(transaction.authenticate_device(token)?);
        transaction.prune()?;
        let talk = transaction.active_talk(&device)?;
        let mut output = Output {
            settings: vec![self.settings(&device)],
            talk,
            talk_offer: talk.and_then(|session| self.signals.offer(session)),
            ..Output::default()
        };
        let mut started = None;
        let mut notice = None;
        let mut action = None;
        match command {
            DeviceCommand::TalkAnswer { session, sdp } => {
                if talk != Some(session) {
                    return Err(Error::Forbidden);
                }
                self.signals.answer(session, sdp)?;
                self.changed();
            }
            DeviceCommand::Voices {} => output.voices = transaction.voices(device.id)?,
            DeviceCommand::Submit {
                speaker,
                turn,
                session,
                text,
            } => {
                let asked = Asked {
                    speaker,
                    turn,
                    session,
                };
                notice = ask_aloud(
                    transaction.as_ref(),
                    &device,
                    talk,
                    asked,
                    Request::Question(text),
                )?;
            }
            DeviceCommand::Read {
                speaker,
                turn,
                session,
                text,
                task,
                page,
            } => {
                if device.muted || talk.is_some() {
                    return Err(Error::Invalid);
                }
                let asked = Asked {
                    speaker,
                    turn,
                    session,
                };
                let reading = self.reading(&device, text, task, page)?;
                notice = ask_aloud(transaction.as_ref(), &device, talk, asked, reading)?;
            }
            DeviceCommand::Poll {} if !device.muted && talk.is_none() => {
                if let Some(claim) = transaction.active_playback(device.id)? {
                    if transaction.parent_alive(&claim.actor, device.family)? {
                        output.authorized_playback = Some(claim.turn);
                    }
                } else {
                    output.playback = claim_playback(transaction.as_ref(), &device)?;
                    output.authorized_playback = output.playback.as_ref().map(|value| value.turn);
                    started = output.playback.as_ref().map(|playback| {
                        let caption = Caption {
                            device: device.id,
                            turn: playback.turn,
                            text: playback.text.clone(),
                            started_at: Utc::now(),
                        };
                        (caption, playback.expires_at)
                    });
                }
            }
            DeviceCommand::PlaybackStatus { turn } if !device.muted && talk.is_none() => {
                output.playback_allowed = playback_allowed(transaction.as_ref(), &device, turn)?;
            }
            DeviceCommand::Complete { turn } => {
                // The device stopped speaking this turn, even one cancelled meanwhile.
                if self.captions.finish(device.id, turn) {
                    self.changed();
                }
                transaction.complete(device.id, turn)?;
            }
            DeviceCommand::Talk { session, pcm } => {
                if talk != Some(session) {
                    return Err(Error::Forbidden);
                }
                output.audio = self.audio.exchange(session, false, pcm)?;
            }
            DeviceCommand::VerifyScreenPin { pin } => {
                if let Err(error) = verify_screen_pin(transaction.as_ref(), &device, &pin) {
                    // Keep the counted failure or lock even though the attempt is refused.
                    transaction.commit()?;
                    return Err(error);
                }
            }
            DeviceCommand::ReportVersions {
                installed,
                available,
                state,
            } => {
                let updates = device.updates.report(installed, available, state)?;
                transaction.store_updates(device.id, &updates)?;
                output.settings = vec![self.settings(&transaction.device(device.id)?)];
            }
            DeviceCommand::ActionSpoken { text } => {
                if device.muted || talk.is_some() || !action_caption(&text) {
                    return Err(Error::Invalid);
                }
                action = Some(Caption {
                    device: device.id,
                    turn: Uuid::new_v4(),
                    text,
                    started_at: Utc::now(),
                });
            }
            DeviceCommand::Poll {} | DeviceCommand::PlaybackStatus { .. } => (),
        }
        transaction.commit()?;
        // A caption starts only for committed playback.
        let captioned = started.is_some();
        if let Some((caption, expires_at)) = started {
            self.captions.start(caption, expires_at);
        }
        // A basic action's reply shows for a short while; it is never stored.
        let acted = action.is_some();
        if let Some(caption) = action {
            let expires_at = caption.started_at + chrono::Duration::seconds(ACTION_CAPTION_SECONDS);
            self.captions.start(caption, expires_at);
        }
        if mutating || captioned || acted {
            self.changed();
        }
        self.notify(notice);
        Ok(output)
    }
}

/// How long parents see what the device said for a basic action.
const ACTION_CAPTION_SECONDS: i64 = 15;
/// The longest basic-action reply shown to parents, in bytes.
const MAX_ACTION_CAPTION_BYTES: usize = 300;

/// A basic action's reply parents may see: short, plain text.
fn action_caption(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= MAX_ACTION_CAPTION_BYTES
        && !text.chars().any(char::is_control)
}

/// Who asked aloud, and the ids the device chose for the turn.
struct Asked {
    speaker: Uuid,
    turn: Uuid,
    session: Uuid,
}

/// Records what an enrolled voice asked aloud as a new turn: a question waiting for
/// approval, or a page read out whose text waits for approval as the answer. Returns the
/// approval notice for the family server.
fn ask_aloud(
    transaction: &dyn Transaction,
    device: &Device,
    talk: Option<Uuid>,
    asked: Asked,
    request: Request,
) -> Result<Option<ApprovalNotice>, Error> {
    if device.muted || talk.is_some() {
        return Err(Error::Invalid);
    }
    if !transaction.enrolled(device.id, asked.speaker)? {
        return Err(Error::Forbidden);
    }
    let (revision, destination) = match request {
        Request::Question(_) => super::routing::destination(transaction, device)?,
        Request::ReadOut { .. } => (Uuid::new_v4(), READ_DESTINATION.to_owned()),
    };
    let origin = Origin::voice(voice_label(transaction, device, asked.speaker)?);
    let scope = Scope {
        family: device.family,
        speaker: asked.speaker,
        device: device.id,
        session: asked.session,
        turn: asked.turn,
        destination_revision: revision,
    };
    let now = Utc::now();
    let expires = now + chrono::Duration::minutes(5);
    let turn = match request {
        Request::Question(text) => Turn::new(scope, text, now, expires)?,
        Request::ReadOut { request, page } => Turn::read_out(scope, request, page, now, expires)?,
    }
    .with_origin(origin);
    transaction.insert(NewTurn {
        turn: &turn,
        destination: &destination,
        actor: None,
    })?;
    Ok(ApprovalNotice::pending(&turn))
}

/// A parent's label for this enrolled voice, if it has one.
fn voice_label(
    transaction: &dyn Transaction,
    device: &Device,
    speaker: Uuid,
) -> Result<Option<asker::VoiceLabel>, Error> {
    Ok(transaction
        .voice_labels(device.id)?
        .into_iter()
        .find(|label| label.speaker == speaker && !label.name.is_empty())
        .map(|label| asker::VoiceLabel {
            name: label.name,
            role: label.role,
        }))
}

/// Checks a PIN entered on the device's screen, counting wrong guesses toward a lock.
fn verify_screen_pin(
    transaction: &dyn Transaction,
    device: &Device,
    pin: &str,
) -> Result<(), Error> {
    let record = transaction
        .screen_pin(device.id)?
        .ok_or(Error::NoScreenPin)?;
    let (verdict, attempts) = record.attempts.attempt(Utc::now().timestamp(), || {
        screen_pin::verify(pin, &record.hash)
    });
    if attempts != record.attempts {
        transaction.store_screen_pin_attempts(device.id, &attempts)?;
    }
    verdict
}

fn claim_playback(
    transaction: &dyn Transaction,
    device: &Device,
) -> Result<Option<Playback>, Error> {
    let Some(claim) = transaction.approved_playback(device.id)? else {
        return Ok(None);
    };
    if !transaction.parent_alive(&claim.actor, device.family)? {
        return Err(Error::Forbidden);
    }
    let mut turn = transaction.load(device, claim.turn)?;
    let effect = turn.claim_playback(&turn.scope().clone(), Utc::now())?;
    transaction.save(&turn, None)?;
    Ok(Some(Playback {
        turn: effect.scope.turn,
        text: effect.text,
        expires_at: effect.expires_at,
    }))
}

fn playback_allowed(
    transaction: &dyn Transaction,
    device: &Device,
    turn: Uuid,
) -> Result<bool, Error> {
    match transaction.playback_actor(device.id, turn)? {
        Some(actor) => transaction.parent_alive(&actor, device.family),
        None => Ok(false),
    }
}
