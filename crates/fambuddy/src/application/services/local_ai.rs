//! The on-device AI as the hub sees it: present only where the installer allowed it (the
//! hub is then given an adapter), answering only while its health check passes, and used
//! only for devices whose license includes On-device AI.
use super::{models::Device, Hub};
use crate::domain::ai_status::LocalStatus;
use crate::{
    application::ports::local_ai::{LocalAi, LocalPrompt},
    domain::{
        homework,
        license::Feature,
        local_ai::{Task, STORY_TIME_BUDGET, TIME_BUDGET},
    },
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

/// One approved request for the on-device AI, with the conversation it continues.
pub(super) struct LocalQuestion<'a> {
    pub text: &'a str,
    pub task: Task,
    pub history: &'a [crate::domain::conversation::Exchange],
}

/// The on-device AI and what the hub last saw of it.
#[derive(Clone)]
pub(super) struct LocalAiState {
    pub(super) ai: Arc<dyn LocalAi>,
    healthy: Arc<AtomicBool>,
    /// One question at a time: the model shares the device with speech.
    pub(super) turns: Arc<Semaphore>,
    /// How long one answer may take (`TIME_BUDGET`; shorter in tests).
    budget: std::time::Duration,
    /// How long one story may take (`STORY_TIME_BUDGET`; shorter in tests).
    story_budget: std::time::Duration,
    /// How long one homework draft may take (`homework::TIME_BUDGET`; shorter in tests).
    pub(super) homework_budget: std::time::Duration,
}

impl Hub {
    /// Uses the on-device AI the installer set up. It is not trusted to answer until a
    /// health check passes.
    pub fn with_local_ai(mut self, ai: Arc<dyn LocalAi>) -> Self {
        self.local = Some(LocalAiState {
            ai,
            healthy: Arc::new(AtomicBool::new(false)),
            turns: Arc::new(Semaphore::new(1)),
            budget: TIME_BUDGET,
            story_budget: STORY_TIME_BUDGET,
            homework_budget: homework::TIME_BUDGET,
        });
        self
    }

    /// A shorter time budget for answers and stories, so tests need not wait minutes.
    #[cfg(test)]
    pub(crate) fn with_local_budget(mut self, budget: std::time::Duration) -> Self {
        if let Some(local) = &mut self.local {
            local.budget = budget;
            local.story_budget = budget;
            local.homework_budget = budget;
        }
        self
    }

    /// Asks the on-device AI whether it answers, and tells parents when that changed.
    pub async fn check_local_ai(&self) {
        let Some(local) = &self.local else {
            return;
        };
        let healthy = local.ai.healthy().await;
        if local.healthy.swap(healthy, Ordering::SeqCst) != healthy {
            self.changed();
        }
    }

    /// The device may use the on-device AI now: it runs here, answers, and the device's
    /// license includes On-device AI.
    pub(super) fn local_ready(&self, device: &Device) -> bool {
        self.local_status(device) == LocalStatus::Ready
    }

    /// Whether the device's on-device AI can answer now, and if not, why.
    pub(super) fn local_status(&self, device: &Device) -> LocalStatus {
        let Some(local) = self.local.as_ref() else {
            return LocalStatus::None;
        };
        if !self.license(device).allows(Feature::OnDeviceAi) {
            LocalStatus::Unlicensed
        } else if local.healthy.load(Ordering::SeqCst) {
            LocalStatus::Ready
        } else {
            LocalStatus::Starting
        }
    }

    /// The on-device AI's answer to an approved request for this task, or `None` when it
    /// cannot give one: not running, unlicensed, an error, over the time budget, unsure,
    /// or arithmetic that disagrees with the exact result.
    pub(super) async fn ask_local(
        &self,
        device: Uuid,
        question: LocalQuestion<'_>,
    ) -> Option<String> {
        let LocalQuestion {
            text: question,
            task,
            history,
        } = question;
        let local = self.local.clone()?;
        // The license is checked again at the moment of use: it may have ended meanwhile.
        if !local.healthy.load(Ordering::SeqCst)
            || !matches!(self.licensed(device, Feature::OnDeviceAi).await, Ok(true))
        {
            return None;
        }
        let budget = match task {
            Task::Story => local.story_budget,
            Task::Answer | Task::Math(_) => local.budget,
        };
        let reply = tokio::time::timeout(budget, async {
            let _turn = local.turns.acquire().await.ok()?;
            local
                .ai
                .reply(LocalPrompt {
                    system: task.system(),
                    question,
                    history,
                    max_tokens: task.max_tokens(),
                    format: None,
                })
                .await
                .ok()
        })
        .await
        .ok()
        .flatten()?;
        task.answer(&reply)
    }
}
