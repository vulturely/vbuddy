//! Tells the family server that a turn waits for a guardian's approval, so it can alert
//! parents who are away. The port carries ids and a kind only: no text can cross it.
use super::{models::ApprovalNotice, remote::RemoteChannel};
use crate::domain::Error;
use async_trait::async_trait;

#[async_trait]
pub trait ApprovalNotifier: Send + Sync {
    /// Sends one notice through one of the device's remote channels.
    async fn notify(&self, remote: &RemoteChannel, notice: ApprovalNotice) -> Result<(), Error>;
}
