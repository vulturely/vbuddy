use super::{
    contracts::Output,
    models::ApprovalNotice,
    repository::Transaction,
    routing::{Job, Routed, Router},
    Hub,
};
use crate::domain::{
    asker::AnswerSource,
    local_ai::Step,
    policy::{Effect, Stage},
    Error,
};
use chrono::Utc;

/// What came back from the AI a job was sent to.
enum Outcome {
    Answer(String, AnswerSource),
    /// The provider failed; nothing is retried.
    CloudFailed,
    /// The on-device AI could not answer; the request goes on to `Step`.
    LocalFailed(Step),
}

impl Hub {
    /// Asks the AI a committed job was claimed for, records what came back and follows a
    /// failed on-device answer to its next step (at most once to the cloud).
    pub(super) async fn dispatch(&self, token: &str, mut job: Job) -> Result<Output, Error> {
        loop {
            let (effect, outcome) = match job {
                Job::Cloud { effect, source } => {
                    let outcome = match self.ask_cloud(token, &effect).await? {
                        Ok(answer) => Outcome::Answer(answer, source),
                        Err(_) => Outcome::CloudFailed,
                    };
                    (effect, outcome)
                }
                Job::Local {
                    effect,
                    after,
                    task,
                } => {
                    let outcome = match self
                        .ask_local(effect.scope.device, &effect.text, task)
                        .await
                    {
                        Some(answer) => Outcome::Answer(answer, AnswerSource::Local),
                        None => Outcome::LocalFailed(after),
                    };
                    (effect, outcome)
                }
            };
            let (output, next) = self.record(token, &effect, outcome).await?;
            match next {
                Some(next) => job = next,
                None => return Ok(output),
            }
        }
    }

    /// Runs an on-device job in the background: it may take up to the time budget, so the
    /// parent's command returns at once and parents see the answer when it arrives.
    pub(super) fn dispatch_later(&self, token: &str, job: Job) {
        let hub = self.clone();
        let token = token.to_owned();
        tokio::spawn(async move {
            // A failure leaves the turn to expire; parents see it as it is.
            let _ = hub.dispatch(&token, job).await;
            hub.changed();
        });
    }

    /// The provider's answer. Authorization here is the dispatch boundary: a sent request
    /// cannot be recalled.
    async fn ask_cloud(
        &self,
        token: &str,
        effect: &Effect,
    ) -> Result<Result<String, Error>, Error> {
        let config = {
            let mut repository = self.repository.lock().await;
            let transaction = repository.begin()?;
            let device = authorize(transaction.as_ref(), token, effect)?;
            let provider =
                transaction.provider(&device, Some(effect.scope.destination_revision))?;
            transaction.commit()?;
            provider.config
        };
        Ok(self
            .provider
            .answer(
                config,
                super::provider::ApprovedQuestion {
                    text: &effect.text,
                    turn: effect.scope.turn,
                    device: effect.scope.device,
                },
            )
            .await)
    }

    /// Records an outcome. A failed on-device answer is routed on in the same transaction;
    /// a new job it creates is returned to be asked next.
    async fn record(
        &self,
        token: &str,
        effect: &Effect,
        outcome: Outcome,
    ) -> Result<(Output, Option<Job>), Error> {
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let device = authorize(transaction.as_ref(), token, effect)?;
        let mut turn = transaction.load(&device, effect.scope.turn)?;
        let scope = effect.scope.clone();
        let mut next = None;
        match outcome {
            Outcome::Answer(answer, source) => {
                if turn
                    .receive_answer(&scope, answer, source, Utc::now())
                    .is_err()
                {
                    turn.cancel(&scope)?;
                }
            }
            Outcome::CloudFailed | Outcome::LocalFailed(Step::Unanswerable | Step::Local) => {
                turn.cancel(&scope)?
            }
            Outcome::LocalFailed(step) => {
                let router = Router {
                    transaction: transaction.as_ref(),
                    device: &device,
                    parent: transaction.parent(token)?.id,
                    local: false,
                };
                // A parent's request goes on to the provider as it was approved.
                let routed = if step == Step::Cloud {
                    turn.reroute(&scope, effect.text.clone(), Utc::now())
                        .map_err(Error::from)
                        .and_then(|()| router.route(&mut turn, step, AnswerSource::Provider))
                } else {
                    router.route(&mut turn, step, AnswerSource::Provider)
                };
                match routed {
                    Ok(Routed::Dispatch(job)) => next = Some(job),
                    Ok(Routed::Waiting(_)) => (),
                    Err(_) => turn.cancel(&scope)?,
                }
            }
        }
        transaction.save(&turn, None)?;
        let output = Output {
            turns: transaction.views(&device)?,
            ..Output::default()
        };
        transaction.commit()?;
        self.notify(ApprovalNotice::pending(&turn));
        Ok((output, next))
    }
}

fn authorize(
    transaction: &dyn Transaction,
    token: &str,
    effect: &Effect,
) -> Result<super::models::Device, Error> {
    let parent = transaction.parent(token)?;
    let device = transaction.device(effect.scope.device)?;
    if parent.family != device.family {
        return Err(Error::Forbidden);
    }
    let turn = transaction.load(&device, effect.scope.turn)?;
    if device.muted
        || turn.stage() != Stage::AwaitingAnswer
        || turn.scope() != &effect.scope
        || Utc::now() >= effect.expires_at
    {
        return Err(Error::Invalid);
    }
    Ok(device)
}
