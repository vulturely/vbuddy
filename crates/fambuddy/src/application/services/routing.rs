//! Sends an approved question to whoever answers it (`domain::local_ai`): the on-device
//! AI, the provider configured for the device, or a parent. A child's question nobody on
//! the device can answer gets the FamBuddy's fixed reply, spoken without approval, and
//! waits for a parent. Runs inside the caller's transaction.
use super::{
    models::{ApprovalNotice, Device, NewTurn, ProviderConfig},
    repository::Transaction,
};
use crate::domain::{
    asker::AnswerSource,
    conversation::Exchange,
    local_ai::{Request, Step, Task},
    policy::{self, Effect, Scope, Turn},
    Error,
};
use chrono::Utc;
use uuid::Uuid;

/// What parents see as the destination of the fixed reply.
const FIXED_REPLY_DESTINATION: &str = "FamBuddy's fixed reply";
/// What parents see as the destination of a question on a device without a provider.
const ON_DEVICE_DESTINATION: &str = "On-device AI";

/// An approved request claimed for an AI. It is committed before the AI is asked.
pub(super) enum Job {
    /// The on-device AI with this task, then `after` when it cannot answer.
    Local {
        effect: Effect,
        after: Step,
        task: Task,
        history: Vec<Exchange>,
    },
    /// The provider configured for the device; its answer is recorded as `source`.
    Cloud {
        effect: Effect,
        source: AnswerSource,
        history: Vec<Exchange>,
    },
}

/// What routing did with a request.
pub(super) enum Routed {
    /// It waits for a parent (a parent device's AI, or a parent after the fixed reply).
    Waiting(Option<ApprovalNotice>),
    /// It was claimed for an AI, to be asked once the transaction is committed.
    Dispatch(Job),
}

/// Routing for one device, as one parent acts on it.
pub(super) struct Router<'a> {
    pub transaction: &'a dyn Transaction,
    pub device: &'a Device,
    /// The acting parent: the only one who may act on the routed request next, and the
    /// one whose presence lets the fixed reply play.
    pub parent: Uuid,
    /// The on-device AI may answer now (`Hub::local_ready`).
    pub local: bool,
    /// Why it may not, for a parent when no AI can answer (`Hub::local_status`).
    pub status: crate::domain::ai_status::LocalStatus,
}

impl Router<'_> {
    /// The provider recorded in the turn's scope, if it is still configured.
    fn provider(&self, scope: &Scope) -> Result<Option<ProviderConfig>, Error> {
        configured(
            self.transaction
                .provider(self.device, Some(scope.destination_revision)),
        )
    }

    /// What routing needs to know about this turn.
    pub fn request(&self, turn: &Turn) -> Result<Request, Error> {
        Ok(Request {
            child: policy::is_child_request(turn),
            mode: self.device.ai_mode,
            local: self.local,
            cloud: self.provider(turn.scope())?.is_some(),
        })
    }

    /// Sends an approved turn on to `step` and saves it. A request no allowed AI can
    /// answer is refused, and the caller's transaction rolls back.
    pub fn route(
        &self,
        turn: &mut Turn,
        step: Step,
        source: AnswerSource,
    ) -> Result<Routed, Error> {
        let scope = turn.scope().clone();
        let now = Utc::now();
        let routed = match step {
            Step::Local => {
                let after = self.request(turn)?.after_local();
                // Decided from the question as asked, so a revision keeps its task.
                let task = Task::of(turn.question());
                // An exact calculation is checked alone; earlier talk cannot change it.
                let history = if matches!(task, Task::Math(_)) {
                    Vec::new()
                } else {
                    self.transaction.conversation(&scope, false)?
                };
                Routed::Dispatch(Job::Local {
                    effect: turn.claim_question(&scope, now)?,
                    after,
                    task,
                    history,
                })
            }
            Step::Cloud => match self.provider(&scope)? {
                // Parent-device AI: the acting parent's app answers; the question stays.
                Some(provider) if provider.config.answered_on_parent_device() => {
                    turn.await_parent_answer(&scope, now)?;
                    Routed::Waiting(None)
                }
                Some(_) => Routed::Dispatch(Job::Cloud {
                    history: self.transaction.conversation(&scope, true)?,
                    effect: turn.claim_question(&scope, now)?,
                    source,
                }),
                None => return Err(self.no_ai(false)),
            },
            Step::NeedsParent => {
                turn.needs_parent(&scope, now)?;
                self.say_fixed_reply(turn)?;
                Routed::Waiting(ApprovalNotice::pending(turn))
            }
            Step::Unanswerable => {
                let cloud = self.provider(&scope)?.is_some();
                return Err(self.no_ai(cloud));
            }
        };
        self.transaction.save(turn, Some(self.parent))?;
        Ok(routed)
    }

    /// Why no allowed AI can answer, for the parent.
    fn no_ai(&self, cloud: bool) -> Error {
        Error::NoAi(crate::domain::ai_status::NoAi {
            local: self.status,
            mode: self.device.ai_mode,
            cloud,
        })
    }

    /// The fixed reply, as a separate turn that is approved by the hub itself and spoken
    /// like an announcement. Its text is the fixed sentence and nothing else; one is
    /// created per question that waits for a parent, so the pending-turn limit does not
    /// apply.
    fn say_fixed_reply(&self, turn: &Turn) -> Result<(), Error> {
        let scope = Scope {
            turn: Uuid::new_v4(),
            destination_revision: Uuid::new_v4(),
            ..turn.scope().clone()
        };
        let reply = Turn::fixed_reply(scope, turn.origin().clone(), Utc::now())?;
        self.transaction.store_turn(NewTurn {
            turn: &reply,
            destination: FIXED_REPLY_DESTINATION,
            actor: Some(self.parent),
        })
    }
}

/// What a new turn on this device records as its destination: the configured provider's
/// revision and destination, or, without a provider, a revision of its own and the
/// on-device AI. Saving a provider later cancels such turns, as any provider change does.
pub(super) fn destination(
    transaction: &dyn Transaction,
    device: &Device,
) -> Result<(Uuid, String), Error> {
    Ok(match configured(transaction.provider(device, None))? {
        Some(provider) => (provider.revision, provider.destination),
        None => (Uuid::new_v4(), ON_DEVICE_DESTINATION.into()),
    })
}

/// A provider lookup: `None` when none is configured; storage failures still fail.
fn configured(lookup: Result<ProviderConfig, Error>) -> Result<Option<ProviderConfig>, Error> {
    match lookup {
        Err(Error::Provider) => Ok(None),
        lookup => lookup.map(Some),
    }
}
