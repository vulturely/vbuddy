//! The FamBuddy's on-device AI: a model on this device, reached only over loopback. The
//! adapter sends exactly what it is given; the kid-safe instructions, time budget and
//! answer rules are application policy (`domain::local_ai`).
use crate::domain::Error;
use async_trait::async_trait;

/// One question for the on-device model.
pub struct LocalPrompt<'a> {
    /// The instructions sent before the question.
    pub system: &'a str,
    pub question: &'a str,
    /// The longest reply, in tokens; a longer one is an error.
    pub max_tokens: u32,
}

#[async_trait]
pub trait LocalAi: Send + Sync {
    /// The model's complete reply, or an error when it gave none.
    async fn reply(&self, prompt: LocalPrompt<'_>) -> Result<String, Error>;
    /// The model is loaded and answering.
    async fn healthy(&self) -> bool;
}
