//! Content-free approval notices to the family server.
use super::{approve, fixture, review, submit, submit_as, Fixture};
use crate::{
    application::{
        models::ApprovalNotice, ports::approvals::ApprovalNotifier, remote_store::RemoteChannel,
        RemoteSetup,
    },
    domain::{policy::ApprovalKind, Error},
    protocol::ParentCommand,
    relay::Peer,
};
use async_trait::async_trait;
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use uuid::Uuid;
use vulture_chat_crypto::execute_state;

/// Reports every notice with the channel it went through. The notice type has no text.
struct Fake {
    sent: mpsc::UnboundedSender<(Uuid, ApprovalNotice)>,
    fail: bool,
}
#[async_trait]
impl ApprovalNotifier for Fake {
    async fn notify(&self, remote: &RemoteChannel, notice: ApprovalNotice) -> Result<(), Error> {
        self.sent
            .send((remote.session.binding.channel, notice))
            .unwrap();
        if self.fail {
            return Err(Error::Provider);
        }
        Ok(())
    }
}

pub(super) fn notifying(
    f: &mut Fixture,
    fail: bool,
) -> mpsc::UnboundedReceiver<(Uuid, ApprovalNotice)> {
    let (sent, received) = mpsc::unbounded_channel();
    f.hub = f
        .hub
        .clone()
        .with_relay("https://vulture.example".into())
        .unwrap()
        .with_approval_notifier(Arc::new(Fake { sent, fail }));
    received
}

/// Turns on remote access for the fixture's device and returns its channel.
pub(super) async fn enable_remote(f: &Fixture) -> Uuid {
    let now = chrono::Utc::now().timestamp() as u64;
    let account = "paired-parent";
    let identity = execute_state(account, json!({"action":"identity"}), None, now).unwrap();
    let channel = Uuid::new_v4();
    f.hub
        .enable_remote(
            &f.parent,
            RemoteSetup {
                device: f.device,
                channel,
                origin: "https://vulture.example".into(),
                credential: format!("vfr_{}", "a".repeat(64)),
                peer: Peer {
                    account_id: account.into(),
                    device_id: identity.output["deviceId"].as_str().unwrap().into(),
                    fingerprint: identity.output["fingerprint"].as_str().unwrap().into(),
                    key_package: identity.output["keyPackages"][0].as_str().unwrap().into(),
                },
            },
        )
        .await
        .unwrap();
    channel
}

pub(super) async fn next(
    received: &mut mpsc::UnboundedReceiver<(Uuid, ApprovalNotice)>,
) -> (Uuid, ApprovalNotice) {
    tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap()
}

pub(super) async fn nothing(received: &mut mpsc::UnboundedReceiver<(Uuid, ApprovalNotice)>) {
    assert!(
        tokio::time::timeout(Duration::from_millis(300), received.recv())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn every_pending_question_and_answer_is_announced_once_by_id() {
    let mut f = fixture().await;
    let mut received = notifying(&mut f, false);
    let channel = enable_remote(&f).await;
    let turn = submit(&f).await;
    let question = ApprovalNotice {
        device: f.device,
        turn,
        kind: ApprovalKind::Question,
    };
    assert_eq!(next(&mut received).await, (channel, question));
    nothing(&mut received).await;
    // Editing the question makes it wait again.
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Edit {
                device: f.device,
                turn,
                text: "Why is the sky blue?".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(next(&mut received).await, (channel, question));
    // Approving sends the question to the provider; its answer waits for approval.
    approve(&f, turn).await;
    let answer = ApprovalNotice {
        kind: ApprovalKind::Answer,
        ..question
    };
    assert_eq!(next(&mut received).await, (channel, answer));
    nothing(&mut received).await;
    f.hub
        .parent(
            &f.parent,
            ParentCommand::Edit {
                device: f.device,
                turn,
                text: "Light scatters.".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(next(&mut received).await, (channel, answer));
    // An approved answer waits for nobody.
    approve(&f, turn).await;
    assert_eq!(
        review(&f).await.stage,
        crate::domain::policy::Stage::AnswerApproved
    );
    nothing(&mut received).await;
}

#[tokio::test]
async fn nothing_is_sent_without_remote_access() {
    let mut f = fixture().await;
    let mut received = notifying(&mut f, false);
    let turn = submit(&f).await;
    approve(&f, turn).await;
    nothing(&mut received).await;
}

#[tokio::test]
async fn failed_notices_never_fail_the_command() {
    let mut f = fixture().await;
    let mut received = notifying(&mut f, true);
    enable_remote(&f).await;
    let turn = submit(&f).await;
    assert_eq!(next(&mut received).await.1.turn, turn);
    assert_eq!(review(&f).await.scope.turn, turn);
    approve(&f, turn).await;
    assert_eq!(next(&mut received).await.1.kind, ApprovalKind::Answer);
}

#[tokio::test]
async fn a_child_s_question_waiting_for_a_parent_is_announced() {
    let mut f = fixture().await;
    let mut received = notifying(&mut f, false);
    let channel = enable_remote(&f).await;
    // This hub has no on-device AI, so a child's approved question waits for a parent.
    let turn = submit_as(&f, f.child).await;
    let question = ApprovalNotice {
        device: f.device,
        turn,
        kind: ApprovalKind::Question,
    };
    assert_eq!(next(&mut received).await, (channel, question));
    approve(&f, turn).await;
    assert_eq!(next(&mut received).await, (channel, question));
    nothing(&mut received).await;
}
