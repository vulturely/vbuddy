use super::{
    contracts::*,
    models::*,
    repository::Transaction,
    routing::{self, Job, Routed, Router},
    Hub,
};
use crate::domain::{
    asker::{AnswerSource, Origin, VoiceLabel},
    license::Feature,
    local_ai::Step,
    policy::{Scope, Stage, Turn},
    screen_pin, Error,
};
use chrono::Utc;
use uuid::Uuid;

enum ParentResult {
    /// The output, a turn that now waits for approval, if any, and an on-device job to
    /// run in the background, if any.
    Done(Box<Output>, Option<ApprovalNotice>, Option<Job>),
    /// A provider job, answered before the command returns.
    Dispatch(Job),
}

struct DeviceAccess<'a> {
    transaction: &'a dyn Transaction,
    parent: Parent,
    device: Device,
    /// The device's on-device AI may answer now.
    local: bool,
}

/// Where a routed request leaves the command: waiting (with its notice), an on-device job
/// for the background, or a provider job to answer now.
fn follow(
    routed: Routed,
    notice: &mut Option<ApprovalNotice>,
    background: &mut Option<Job>,
) -> Option<ParentResult> {
    match routed {
        Routed::Waiting(waiting) => *notice = waiting,
        Routed::Dispatch(job @ Job::Local { .. }) => *background = Some(job),
        Routed::Dispatch(job) => return Some(ParentResult::Dispatch(job)),
    }
    None
}

impl Hub {
    pub async fn parent(&self, token: &str, command: ParentCommand) -> Result<Output, Error> {
        let mutating = !matches!(
            command,
            ParentCommand::List { .. } | ParentCommand::Talk { .. }
        );
        let result = {
            let mut repository = self.repository.lock().await;
            let transaction = repository.begin()?;
            let result = self.parent_command(transaction.as_ref(), token, command)?;
            transaction.commit()?;
            result
        };
        if mutating {
            self.changed();
        }
        let output = match result {
            ParentResult::Done(output, notice, background) => {
                self.notify(notice);
                if let Some(job) = background {
                    self.dispatch_later(token, job);
                }
                Ok(*output)
            }
            ParentResult::Dispatch(job) => self.dispatch(token, job).await,
        };
        if mutating {
            self.changed();
        }
        output
    }

    fn parent_command(
        &self,
        transaction: &dyn Transaction,
        token: &str,
        command: ParentCommand,
    ) -> Result<ParentResult, Error> {
        let parent = transaction.parent(token)?;
        transaction.prune()?;
        match command {
            ParentCommand::Logout {} => {
                transaction.logout(parent.id)?;
                Ok(ParentResult::Done(Box::default(), None, None))
            }
            ParentCommand::List { family } => {
                if family != parent.family {
                    return Err(Error::Forbidden);
                }
                let mut output = Output::default();
                let devices: Vec<Device> = transaction
                    .devices(family)?
                    .into_iter()
                    .filter(|device| parent.device.is_none_or(|id| id == device.id))
                    .collect();
                for device in &devices {
                    output.settings.push(self.settings(device));
                    output.turns.extend(transaction.views(device)?);
                    output
                        .voice_labels
                        .extend(transaction.voice_labels(device.id)?);
                }
                output.captions = self.captions.shown(&devices);
                Ok(ParentResult::Done(Box::new(output), None, None))
            }
            command => {
                let device = self.licensed_device(
                    transaction.device(command.device_id().ok_or(Error::Invalid)?)?,
                );
                if device.family != parent.family || parent.device.is_some_and(|id| id != device.id)
                {
                    return Err(Error::Forbidden);
                }
                let access = DeviceAccess {
                    transaction,
                    parent,
                    local: self.local_ready(&device),
                    device,
                };
                self.device_action(&access, command)
            }
        }
    }

    fn device_action(
        &self,
        access: &DeviceAccess<'_>,
        command: ParentCommand,
    ) -> Result<ParentResult, Error> {
        let transaction = access.transaction;
        let device = &access.device;
        let mut notice = None;
        let mut background = None;
        match command {
            ParentCommand::Configure {
                wake_word, muted, ..
            } => {
                validate_wake_word(&wake_word)?;
                transaction.configure(&Settings {
                    device: device.id,
                    wake_word,
                    muted,
                    camera_enabled: device.camera_enabled,
                    captions_enabled: device.captions_enabled,
                    screen_pin_set: device.screen_pin_set,
                    updates: device.updates.clone(),
                    license: License::default(),
                    ai_mode: Default::default(),
                    local_ai: false,
                })?;
                if muted {
                    self.captions.clear(device.id);
                }
            }
            ParentCommand::ConfigureCamera { enabled, .. } => {
                if enabled {
                    self.require(device, Feature::LiveCamera)?;
                }
                transaction.configure_camera(device.id, enabled)?
            }
            ParentCommand::ConfigureCaptions { enabled, .. } => {
                transaction.store_captions(device.id, enabled)?
            }
            ParentCommand::ConfigureScreenPin { pin, .. } => {
                let hash = if pin.is_empty() {
                    None
                } else {
                    Some(screen_pin::hash(&pin)?)
                };
                transaction.store_screen_pin(device.id, hash.as_deref())?
            }
            ParentCommand::ConfigureUpdates { automatic, .. } => {
                transaction.store_updates(device.id, &device.updates.configure(automatic))?
            }
            ParentCommand::InstallUpdate { .. } => {
                transaction.store_updates(device.id, &device.updates.request()?)?
            }
            ParentCommand::SaveProvider { config, .. } => {
                let provider = ProviderConfig {
                    revision: Uuid::new_v4(),
                    destination: self.provider.destination(&config)?,
                    config,
                };
                transaction.save_provider(device, &provider)?;
            }
            ParentCommand::Revoke { .. } => {
                transaction.revoke_device(device.id)?;
                self.captions.clear(device.id);
                return Ok(ParentResult::Done(Box::default(), None, None));
            }
            ParentCommand::Announce { text, .. } => access.announce(text)?,
            ParentCommand::Ask { text, .. } => {
                if let Some(result) = follow(access.ask(text)?, &mut notice, &mut background) {
                    return Ok(result);
                }
            }
            ParentCommand::ConfigureAiMode { mode, .. } => {
                transaction.store_ai_mode(device.id, mode)?
            }
            ParentCommand::AskCloud { turn, .. } => {
                access.require_unmuted()?;
                let mut turn = transaction.load(device, turn)?;
                turn.ask_cloud(&turn.scope().clone(), Utc::now())?;
                // Only the provider configured for the device, as the parent chose.
                let routed = access
                    .router()
                    .route(&mut turn, Step::Cloud, AnswerSource::Cloud)?;
                if let Some(result) = follow(routed, &mut notice, &mut background) {
                    return Ok(result);
                }
            }
            ParentCommand::Edit { turn, text, .. } => {
                let mut turn = transaction.load(device, turn)?;
                turn.edit(&turn.scope().clone(), text, Utc::now())?;
                transaction.save(&turn, None)?;
                notice = ApprovalNotice::pending(&turn);
            }
            ParentCommand::Revise {
                turn, instruction, ..
            } => {
                access.require_unmuted()?;
                let mut turn = transaction.load(device, turn)?;
                turn.revise(&turn.scope().clone(), &instruction, Utc::now())?;
                // Back to the AI that wrote the answer: the on-device AI, the provider
                // revision recorded in the scope, or this parent's app for parent-device AI.
                let router = access.router();
                let step = router.request(&turn)?.revision(turn.answered_by());
                let source = match turn.answered_by() {
                    AnswerSource::Cloud => AnswerSource::Cloud,
                    _ => AnswerSource::Provider,
                };
                let routed = router.route(&mut turn, step, source)?;
                if let Some(result) = follow(routed, &mut notice, &mut background) {
                    return Ok(result);
                }
            }
            ParentCommand::InstallLicense { token, .. } => {
                self.install_license(transaction, device, &token)?
            }
            ParentCommand::LabelVoice {
                speaker,
                name,
                role,
                ..
            } => {
                transaction.store_voice_label(
                    device.id,
                    speaker,
                    &VoiceLabel::new(&name, role)?,
                )?;
            }
            ParentCommand::Cancel { turn, .. } => {
                let mut turn = transaction.load(device, turn)?;
                turn.cancel(&turn.scope().clone())?;
                transaction.save(&turn, None)?;
                transaction.cancel(turn.scope().turn)?;
                self.captions.finish(device.id, turn.scope().turn);
            }
            ParentCommand::Approve { turn, review, .. } => {
                access.require_unmuted()?;
                let mut turn = transaction.load(device, turn)?;
                let scope = turn.scope().clone();
                turn.approve(&scope, &review, Utc::now())?;
                if turn.stage() == Stage::QuestionApproved {
                    let routed = access.route_question(&mut turn)?;
                    if let Some(result) = follow(routed, &mut notice, &mut background) {
                        return Ok(result);
                    }
                } else {
                    transaction.save(&turn, Some(access.parent.id))?;
                }
            }
            ParentCommand::Answer { turn, text, .. } => {
                access.require_unmuted()?;
                let mut turn = transaction.load(device, turn)?;
                let scope = turn.scope().clone();
                // Any parent may answer a question that waits for them. Otherwise only
                // parent-device AI accepts answers from the parent app; providers on the
                // device are never bypassed. The answer still needs parent review.
                if turn.stage() != Stage::NeedsParent {
                    if !access.answered_on_parent_device(&scope)? {
                        return Err(Error::Forbidden);
                    }
                    // Only the parent who approved the question answers it.
                    if transaction.turn_actor(device.id, scope.turn)?
                        != Some(access.parent.id.to_string())
                    {
                        return Err(Error::Forbidden);
                    }
                }
                turn.receive_answer(&scope, text, AnswerSource::ParentDevice, Utc::now())?;
                transaction.save(&turn, Some(access.parent.id))?;
                notice = ApprovalNotice::pending(&turn);
            }
            ParentCommand::StartTalk { .. } => {
                access.require_unmuted()?;
                let lease = access.lease(Uuid::new_v4());
                transaction.start_talk(&lease)?;
                self.captions.clear(device.id);
                return Ok(ParentResult::Done(
                    Box::new(Output {
                        talk: Some(lease.session),
                        ..Output::default()
                    }),
                    None,
                    None,
                ));
            }
            ParentCommand::Talk { session, pcm, .. } => {
                access.require_unmuted()?;
                transaction.renew_talk(&access.lease(session))?;
                let audio = self.audio.exchange(session, true, pcm)?;
                return Ok(ParentResult::Done(
                    Box::new(Output {
                        talk: Some(session),
                        audio,
                        ..Output::default()
                    }),
                    None,
                    None,
                ));
            }
            ParentCommand::StopTalk { session, .. } => {
                transaction.stop_talk(&access.lease(session))?;
                self.audio.remove(session);
                self.signals.remove(session);
            }
            ParentCommand::Logout {} | ParentCommand::List { .. } => return Err(Error::Invalid),
        }
        let device = transaction.device(device.id)?;
        Ok(ParentResult::Done(
            Box::new(Output {
                settings: vec![self.settings(&device)],
                turns: transaction.views(&device)?,
                captions: self.captions.shown(std::slice::from_ref(&device)),
                voice_labels: transaction.voice_labels(device.id)?,
                ..Output::default()
            }),
            notice,
            background,
        ))
    }
}

impl DeviceAccess<'_> {
    fn answered_on_parent_device(&self, scope: &Scope) -> Result<bool, Error> {
        Ok(self
            .transaction
            .provider(&self.device, Some(scope.destination_revision))?
            .config
            .answered_on_parent_device())
    }

    fn router(&self) -> Router<'_> {
        Router {
            transaction: self.transaction,
            device: &self.device,
            parent: self.parent.id,
            local: self.local,
        }
    }

    /// An approved question goes to whoever answers it first (`local_ai::Request::first`).
    /// Only the approving parent may act on it next.
    fn route_question(&self, turn: &mut Turn) -> Result<Routed, Error> {
        let router = self.router();
        let step = router.request(turn)?.first();
        router.route(turn, step, AnswerSource::Provider)
    }

    /// A parent's own question for the device's AI. Asking it approves it; the answer
    /// still needs the parent's approval before it is spoken.
    fn ask(&self, text: String) -> Result<Routed, Error> {
        self.require_unmuted()?;
        if self.transaction.active_talk(&self.device)?.is_some() {
            return Err(Error::Invalid);
        }
        let (revision, destination) = routing::destination(self.transaction, &self.device)?;
        let now = Utc::now();
        let scope = Scope {
            family: self.device.family,
            speaker: self.parent.id,
            device: self.device.id,
            session: Uuid::new_v4(),
            turn: Uuid::new_v4(),
            destination_revision: revision,
        };
        let mut turn = Turn::new(scope.clone(), text, now, now + chrono::Duration::minutes(5))?
            .with_origin(Origin::parent_app());
        self.transaction.insert(NewTurn {
            turn: &turn,
            destination: &destination,
            actor: Some(self.parent.id),
        })?;
        let review = turn.review(&scope, now)?.id;
        turn.approve(&scope, &review, now)?;
        self.route_question(&mut turn)
    }

    fn require_unmuted(&self) -> Result<(), Error> {
        if self.device.muted {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    fn lease(&self, session: Uuid) -> TalkLease {
        TalkLease {
            video: false,
            device: self.device.id,
            session,
            owner: self.parent.id,
        }
    }

    fn announce(&self, text: String) -> Result<(), Error> {
        self.require_unmuted()?;
        let now = Utc::now();
        let scope = Scope {
            family: self.device.family,
            speaker: self.parent.id,
            device: self.device.id,
            session: Uuid::new_v4(),
            turn: Uuid::new_v4(),
            destination_revision: Uuid::new_v4(),
        };
        let mut turn = Turn::new(
            scope.clone(),
            text.clone(),
            now,
            now + chrono::Duration::minutes(2),
        )?
        .with_origin(Origin::parent_app());
        // Parent-authored announcements are local actions, never provider requests.
        let review = turn.review(&scope, now)?.id;
        turn.approve(&scope, &review, now)?;
        turn.claim_question(&scope, now)?;
        turn.receive_answer(&scope, text, AnswerSource::Parent, now)?;
        let review = turn.review(&scope, now)?.id;
        turn.approve(&scope, &review, now)?;
        self.transaction.insert(NewTurn {
            turn: &turn,
            destination: "Local announcement",
            actor: Some(self.parent.id),
        })
    }
}

fn validate_wake_word(value: &str) -> Result<(), Error> {
    if !(2..=60).contains(&value.len())
        || value.trim() != value
        || !value.chars().all(|c| c.is_ascii_lowercase() || c == ' ')
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
