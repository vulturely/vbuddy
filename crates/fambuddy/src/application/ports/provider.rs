use crate::domain::{AiConfig, Error};
use async_trait::async_trait;
pub struct ApprovedQuestion<'a> {
    pub text: &'a str,
    pub turn: uuid::Uuid,
    pub device: uuid::Uuid,
    /// The conversation's earlier exchanges, oldest first (`domain::conversation`).
    pub history: &'a [crate::domain::conversation::Exchange],
}
#[async_trait]
pub trait Provider: Send + Sync {
    fn destination(&self, config: &AiConfig) -> Result<String, Error>;
    async fn answer(
        &self,
        config: AiConfig,
        question: ApprovedQuestion<'_>,
    ) -> Result<String, Error>;
}
