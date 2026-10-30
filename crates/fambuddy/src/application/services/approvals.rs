//! Content-free notices to the family server that a turn waits for approval. They are sent
//! in the background after the change is committed and can never block or fail it.
use super::{models::ApprovalNotice, Hub};
#[cfg(feature = "remote-relay")]
use {
    crate::{application::ports::approvals::ApprovalNotifier, domain::license::Feature},
    std::sync::Arc,
    std::time::Duration,
};

/// How long one notice may take before it is given up.
#[cfg(feature = "remote-relay")]
const NOTICE_TIMEOUT: Duration = Duration::from_secs(5);

impl Hub {
    /// Sends approval notices through the device's remote channels.
    #[cfg(feature = "remote-relay")]
    pub fn with_approval_notifier(mut self, notifier: Arc<dyn ApprovalNotifier>) -> Self {
        self.notifier = Some(notifier);
        self
    }

    /// Tells the family server about a turn that now waits for approval, when the device
    /// has remote access and its license includes Server alerts. Failures are ignored:
    /// parents nearby still see the turn.
    pub(super) fn notify(&self, notice: Option<ApprovalNotice>) {
        #[cfg(feature = "remote-relay")]
        if let (Some(notice), Some(notifier)) = (notice, self.notifier.clone()) {
            let hub = self.clone();
            tokio::spawn(async move { hub.deliver(notifier.as_ref(), notice).await });
        }
        #[cfg(not(feature = "remote-relay"))]
        let _ = notice;
    }

    /// One notice is enough: every channel of a device reaches the same family.
    #[cfg(feature = "remote-relay")]
    async fn deliver(&self, notifier: &dyn ApprovalNotifier, notice: ApprovalNotice) {
        // Server alerts are paid; without them nothing reaches the family server.
        if !matches!(
            self.licensed(notice.device, Feature::ServerAlerts).await,
            Ok(true)
        ) {
            return;
        }
        // Without remote access there are no channels at the configured family server.
        let Ok(channels) = self.remote_channels().await else {
            return;
        };
        for remote in channels
            .iter()
            .filter(|remote| remote.session.binding.device == notice.device)
        {
            if let Ok(Ok(())) =
                tokio::time::timeout(NOTICE_TIMEOUT, notifier.notify(remote, notice)).await
            {
                return;
            }
        }
    }
}
