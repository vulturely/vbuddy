//! Homework a parent asks the FamBuddy's on-device AI to write (`domain::homework`). The
//! draft goes straight back to the parent: nothing is stored, spoken or shown on the
//! device. Without a ready, licensed on-device AI it is refused, so the parent's app can
//! use the cloud instead.
use super::Hub;
use crate::{
    application::ports::local_ai::LocalPrompt,
    domain::{
        homework::{self, Draft, Request},
        Error,
    },
};
use uuid::Uuid;

impl Hub {
    /// Writes a homework draft on `device` for the parent holding `token`.
    pub async fn generate_homework(
        &self,
        token: &str,
        device: Uuid,
        request: Request,
    ) -> Result<Draft, Error> {
        request.validate()?;
        {
            let mut repository = self.repository.lock().await;
            let transaction = repository.begin()?;
            let parent = transaction.parent(token)?;
            let found = transaction.device(device)?;
            if found.family != parent.family || parent.device.is_some_and(|id| id != found.id) {
                return Err(Error::Forbidden);
            }
            if !self.local_ready(&self.licensed_device(found)) {
                return Err(Error::Provider);
            }
        }
        let local = self.local.clone().ok_or(Error::Provider)?;
        let schema = homework::schema(request.question_count);
        let message = request.message();
        // Homework never queues for the model: a spoken answer may be waiting on it, and a
        // parent's app uses the cloud instead while the model is busy.
        let _turn = local.turns.try_acquire().map_err(|_| Error::Provider)?;
        let reply = tokio::time::timeout(local.homework_budget, async {
            local
                .ai
                .reply(LocalPrompt {
                    system: homework::PROMPT,
                    question: &message,
                    history: &[],
                    max_tokens: homework::MAX_TOKENS,
                    format: Some(&schema),
                })
                .await
        })
        .await
        .map_err(|_| Error::Provider)??;
        homework::parse(&reply, &request)
    }
}
