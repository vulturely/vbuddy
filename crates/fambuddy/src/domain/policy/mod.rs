//! Approval state machine. The hub authenticates actors and persists transitions
//! in SQLCipher before dispatch or playback. This module binds exact reviews;
//! it does not itself authorize network access or authenticate callers.
use super::{
    asker::{AnswerSource, AskerRole, Origin},
    conversation::{self, Exchange},
    local_ai::FIXED_REPLY,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const MAX_TEXT_BYTES: usize = 8_000;
/// The longest instruction a parent may give when asking for a different answer, in characters.
const MAX_INSTRUCTION_CHARS: usize = 500;
const MAX_TURN_MINUTES: i64 = 5;
/// How long the fixed reply may wait to be spoken.
const FIXED_REPLY_MINUTES: i64 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub family: Uuid,
    pub speaker: Uuid,
    pub device: Uuid,
    pub session: Uuid,
    pub turn: Uuid,
    /// Immutable provider configuration revision, including endpoint and model.
    /// Never resolve this to mutable "current provider" settings at dispatch.
    pub destination_revision: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    QuestionPending,
    QuestionApproved,
    AwaitingAnswer,
    AnswerPending,
    AnswerApproved,
    PlaybackClaimed,
    Cancelled,
    /// The on-device AI could not answer a child's question. The FamBuddy said so with its
    /// fixed reply; the question waits for a parent to answer it, ask the cloud or cancel.
    NeedsParent,
}

/// What a pending turn waits for a parent to approve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalKind {
    Question,
    Answer,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Invalid conversation input.")]
    Invalid,
    #[error("Conversation expired.")]
    Expired,
    #[error("Conversation scope does not match.")]
    WrongScope,
    #[error("Review is stale or does not match the exact content.")]
    StaleReview,
    #[error("Conversation action is not allowed in the current state.")]
    InvalidTransition,
}

/// Opaque review receipt, not a credential or cryptographic authorization token.
/// A parent API must authenticate its caller independently of this value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewId([u8; 32]);

impl ReviewId {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        Ok(Self(bytes.try_into().map_err(|_| Error::Invalid)?))
    }
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Intentionally not Debug/Serialize: request bodies must not enter routine logs.
pub struct Review<'a> {
    pub id: ReviewId,
    pub text: &'a str,
    pub scope: &'a Scope,
    pub stage: Stage,
    pub expires_at: DateTime<Utc>,
}

/// A claimed effect contains only the reviewed text and its immutable scope.
/// The caller must durably commit the claim and recheck authority before use.
pub struct Effect {
    pub scope: Scope,
    pub text: String,
    pub expires_at: DateTime<Utc>,
}

/// Persist only in authenticated encrypted storage, never accept this type as
/// a network request. Device payloads cannot restore an approved state.
#[derive(Serialize, Deserialize)]
pub struct Turn {
    scope: Scope,
    expires_at: DateTime<Utc>,
    stage: Stage,
    revision: u64,
    text: String,
    /// The question as asked or last edited, kept after it is answered so a parent can ask
    /// for a different answer. Empty for turns stored before questions were kept.
    #[serde(default)]
    question: String,
    #[serde(default)]
    origin: Origin,
    #[serde(default)]
    answered_by: AnswerSource,
    /// The question was sent to an AI away from the device (the provider, a cloud AI or a
    /// parent device's AI) for the destination in the scope. Kept when a parent later
    /// edits the answer; it decides where this exchange may be sent as history.
    #[serde(default)]
    remote: bool,
    /// Text read from a page with the camera: never part of a conversation's history.
    #[serde(default)]
    page: bool,
}

impl Turn {
    pub fn new(
        scope: Scope,
        question: String,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Self, Error> {
        validate_text(&question)?;
        // A nil speaker is a voice the device could not tell apart, asked as a child.
        if [
            scope.family,
            scope.device,
            scope.session,
            scope.turn,
            scope.destination_revision,
        ]
        .iter()
        .any(Uuid::is_nil)
            || expires_at <= now
            || expires_at > now + Duration::minutes(MAX_TURN_MINUTES)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            scope,
            expires_at,
            stage: Stage::QuestionPending,
            revision: 1,
            text: question.clone(),
            question,
            origin: Origin::default(),
            answered_by: AnswerSource::Unspecified,
            remote: false,
            page: false,
        })
    }

    /// The FamBuddy's fixed reply when its on-device AI cannot answer a child: a turn
    /// approved by the hub itself and ready to be spoken, like an announcement. Its text
    /// is always `local_ai::FIXED_REPLY`; nothing a model or a request writes reaches it.
    pub fn fixed_reply(scope: Scope, origin: Origin, now: DateTime<Utc>) -> Result<Self, Error> {
        let mut turn = Self::new(
            scope,
            FIXED_REPLY.into(),
            now,
            now + Duration::minutes(FIXED_REPLY_MINUTES),
        )?
        .with_origin(origin);
        turn.question.clear();
        turn.answered_by = AnswerSource::Local;
        turn.stage = Stage::AnswerApproved;
        Ok(turn)
    }

    /// A parent's "Say it" from VFAM: approved by the parent who wrote it and ready to be
    /// spoken. It answers no question, so it is never part of a conversation's history.
    pub fn announcement(
        scope: Scope,
        text: String,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Self, Error> {
        let mut turn = Self::new(scope, text, now, expires_at)?.with_origin(Origin::parent_app());
        turn.question.clear();
        turn.answered_by = AnswerSource::Parent;
        turn.stage = Stage::AnswerApproved;
        Ok(turn)
    }

    /// "Read this" with a page held up to the camera: the request is the question and
    /// the text the device read is the answer, written on the device (`Local`). It waits
    /// for a parent's approval like any answer.
    pub fn read_out(
        scope: Scope,
        request: String,
        page: String,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Self, Error> {
        validate_text(&page)?;
        let mut turn = Self::new(scope, request, now, expires_at)?;
        turn.text = page;
        turn.answered_by = AnswerSource::Local;
        turn.page = true;
        turn.stage = Stage::AnswerPending;
        Ok(turn)
    }

    /// Records who asked; set once when the turn is created.
    pub fn with_origin(mut self, origin: Origin) -> Self {
        self.origin = origin;
        self
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    pub fn answered_by(&self) -> AnswerSource {
        self.answered_by
    }

    /// The question as asked or last edited; empty once cancelled, for a fixed reply or an
    /// announcement, and for turns stored before questions were kept.
    pub fn question(&self) -> &str {
        &self.question
    }

    /// The answer a parent approved, while it waits to be spoken or is being spoken.
    pub fn approved_answer(&self) -> Option<&str> {
        (matches!(self.stage, Stage::AnswerApproved | Stage::PlaybackClaimed)
            && !self.text.is_empty())
        .then_some(self.text.as_str())
    }

    /// Whether the question was sent to an AI away from the device for its destination.
    pub fn sent_away(&self) -> bool {
        self.remote
    }

    /// This approved question and answer as an exchange of its speaker's conversation,
    /// once the answer is approved to be spoken. A fixed reply, an announcement, text read
    /// from a page and a voice the device could not tell apart have none.
    pub fn exchange(&self) -> Option<Exchange> {
        conversation::speaker(self.scope.speaker)?;
        (self.stage == Stage::AnswerApproved
            && !self.page
            && !self.question.trim().is_empty()
            && !self.text.trim().is_empty())
        .then(|| Exchange {
            question: self.question.clone(),
            answer: self.text.clone(),
        })
    }

    /// What a parent must approve now, if anything.
    pub fn pending_approval(&self) -> Option<ApprovalKind> {
        match self.stage {
            Stage::QuestionPending => Some(ApprovalKind::Question),
            Stage::AnswerPending => Some(ApprovalKind::Answer),
            // Parents hear about a question that waits for them, like one to approve.
            Stage::NeedsParent => Some(ApprovalKind::Question),
            _ => None,
        }
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }
    pub fn expires_at(&self) -> DateTime<Utc> {
        self.expires_at
    }

    fn check(&self, scope: &Scope, now: DateTime<Utc>) -> Result<(), Error> {
        if &self.scope != scope {
            return Err(Error::WrongScope);
        }
        if now >= self.expires_at {
            return Err(Error::Expired);
        }
        Ok(())
    }

    pub fn review(&self, scope: &Scope, now: DateTime<Utc>) -> Result<Review<'_>, Error> {
        self.check(scope, now)?;
        if !matches!(self.stage, Stage::QuestionPending | Stage::AnswerPending) {
            return Err(Error::InvalidTransition);
        }
        // Tuple serialization is unambiguous; the domain label prevents reuse
        // as another type of digest. Exact UTF-8 bytes are preserved, not trimmed.
        let bytes = serde_json::to_vec(&(
            "fambuddy-review-v1",
            &self.scope,
            self.stage,
            self.revision,
            self.expires_at.timestamp(),
            self.expires_at.timestamp_subsec_nanos(),
            &self.text,
        ))
        .map_err(|_| Error::Invalid)?;
        Ok(Review {
            id: ReviewId(Sha256::digest(bytes).into()),
            text: &self.text,
            scope: &self.scope,
            stage: self.stage,
            expires_at: self.expires_at,
        })
    }

    pub fn approve(
        &mut self,
        scope: &Scope,
        review: &ReviewId,
        now: DateTime<Utc>,
    ) -> Result<(), Error> {
        if self.review(scope, now)?.id != *review {
            return Err(Error::StaleReview);
        }
        self.stage = match self.stage {
            Stage::QuestionPending => Stage::QuestionApproved,
            Stage::AnswerPending => Stage::AnswerApproved,
            _ => return Err(Error::InvalidTransition),
        };
        Ok(())
    }

    /// Every edit invalidates approval, even an edit back to earlier text.
    pub fn edit(&mut self, scope: &Scope, text: String, now: DateTime<Utc>) -> Result<(), Error> {
        self.check(scope, now)?;
        validate_text(&text)?;
        let stage = match self.stage {
            Stage::QuestionPending | Stage::QuestionApproved => Stage::QuestionPending,
            // A parent's own answer to a question that waits for them.
            Stage::AnswerPending | Stage::AnswerApproved | Stage::NeedsParent => {
                Stage::AnswerPending
            }
            _ => return Err(Error::InvalidTransition),
        };
        self.revision = self.revision.checked_add(1).ok_or(Error::Invalid)?;
        if stage == Stage::QuestionPending {
            self.question.clone_from(&text);
        } else {
            self.answered_by = AnswerSource::Parent;
        }
        self.text = text;
        self.stage = stage;
        Ok(())
    }

    /// Consume once before external dispatch. A lost response is not retryable.
    pub fn claim_question(&mut self, scope: &Scope, now: DateTime<Utc>) -> Result<Effect, Error> {
        self.claim(scope, now, Stage::QuestionApproved, Stage::AwaitingAnswer)
    }

    /// Parent-device AI: the approved question waits for the approving parent's app to
    /// answer it. The text is kept, so that app can still read it after a restart.
    pub fn await_parent_answer(&mut self, scope: &Scope, now: DateTime<Utc>) -> Result<(), Error> {
        self.check(scope, now)?;
        if self.stage != Stage::QuestionApproved {
            return Err(Error::InvalidTransition);
        }
        self.stage = Stage::AwaitingAnswer;
        Ok(())
    }

    /// The question still waiting for a parent's answer, if any: one a parent device's AI
    /// answers, or one the on-device AI could not answer.
    pub fn awaiting_question(&self) -> Option<&str> {
        (matches!(self.stage, Stage::AwaitingAnswer | Stage::NeedsParent) && !self.text.is_empty())
            .then_some(self.text.as_str())
    }

    /// The on-device AI could not answer a child's question, or could not be asked. The
    /// question waits for a parent, who gets a fresh turn lifetime to act on it.
    pub fn needs_parent(&mut self, scope: &Scope, now: DateTime<Utc>) -> Result<(), Error> {
        self.check(scope, now)?;
        if !matches!(self.stage, Stage::QuestionApproved | Stage::AwaitingAnswer)
            || self.question.is_empty()
        {
            return Err(Error::InvalidTransition);
        }
        self.revision = self.revision.checked_add(1).ok_or(Error::Invalid)?;
        self.text.clone_from(&self.question);
        self.stage = Stage::NeedsParent;
        self.expires_at = now + Duration::minutes(MAX_TURN_MINUTES);
        Ok(())
    }

    /// A parent chose to send a question that waits for them to the cloud: it is approved
    /// again, to be routed to the provider recorded in the scope.
    pub fn ask_cloud(&mut self, scope: &Scope, now: DateTime<Utc>) -> Result<(), Error> {
        self.check(scope, now)?;
        if self.stage != Stage::NeedsParent || self.question.is_empty() {
            return Err(Error::InvalidTransition);
        }
        self.revision = self.revision.checked_add(1).ok_or(Error::Invalid)?;
        self.text.clone_from(&self.question);
        self.stage = Stage::QuestionApproved;
        Ok(())
    }

    /// The on-device AI could not answer a parent's request that may go on to the cloud:
    /// the same approved request is approved again, to be routed to the provider.
    pub fn reroute(
        &mut self,
        scope: &Scope,
        request: String,
        now: DateTime<Utc>,
    ) -> Result<(), Error> {
        self.check(scope, now)?;
        if self.stage != Stage::AwaitingAnswer {
            return Err(Error::InvalidTransition);
        }
        validate_text(&request)?;
        self.revision = self.revision.checked_add(1).ok_or(Error::Invalid)?;
        self.text = request;
        self.stage = Stage::QuestionApproved;
        Ok(())
    }

    pub fn receive_answer(
        &mut self,
        scope: &Scope,
        answer: String,
        source: AnswerSource,
        now: DateTime<Utc>,
    ) -> Result<(), Error> {
        self.check(scope, now)?;
        if !matches!(self.stage, Stage::AwaitingAnswer | Stage::NeedsParent) {
            return Err(Error::InvalidTransition);
        }
        validate_text(&answer)?;
        self.revision = self.revision.checked_add(1).ok_or(Error::Invalid)?;
        self.text = answer;
        self.answered_by = source;
        self.remote |= source.is_away();
        self.stage = Stage::AnswerPending;
        Ok(())
    }

    /// A parent asks for a different answer to the pending one. The question, that answer and
    /// the instruction become the next request, approved by this request, so the caller must
    /// route it in the same transaction exactly like an approved question: claim it for the
    /// provider revision recorded in the scope, or keep it for the parent device's AI. The
    /// revision changes, so a receipt for the old answer can no longer approve anything.
    pub fn revise(
        &mut self,
        scope: &Scope,
        instruction: &str,
        now: DateTime<Utc>,
    ) -> Result<(), Error> {
        self.check(scope, now)?;
        if self.stage != Stage::AnswerPending || self.question.is_empty() {
            return Err(Error::InvalidTransition);
        }
        let instruction = instruction.trim();
        validate_text(instruction)?;
        if instruction.chars().count() > MAX_INSTRUCTION_CHARS {
            return Err(Error::Invalid);
        }
        let prompt = revision_prompt(&self.question, &self.text, instruction)?;
        self.revision = self.revision.checked_add(1).ok_or(Error::Invalid)?;
        self.text = prompt;
        self.stage = Stage::QuestionApproved;
        Ok(())
    }

    /// This claims playback; it does not assert that a device played the answer. The
    /// answer and its question stay while it is spoken, so parents see what is being said;
    /// the stored turn is erased when the device completes it.
    pub fn claim_playback(&mut self, scope: &Scope, now: DateTime<Utc>) -> Result<Effect, Error> {
        self.check(scope, now)?;
        if self.stage != Stage::AnswerApproved {
            return Err(Error::InvalidTransition);
        }
        self.stage = Stage::PlaybackClaimed;
        Ok(Effect {
            scope: self.scope.clone(),
            text: self.text.clone(),
            expires_at: self.expires_at,
        })
    }

    fn claim(
        &mut self,
        scope: &Scope,
        now: DateTime<Utc>,
        from: Stage,
        to: Stage,
    ) -> Result<Effect, Error> {
        self.check(scope, now)?;
        if self.stage != from {
            return Err(Error::InvalidTransition);
        }
        self.stage = to;
        // The question is kept in `question`; the request text leaves with the claim.
        Ok(Effect {
            scope: self.scope.clone(),
            text: std::mem::take(&mut self.text),
            expires_at: self.expires_at,
        })
    }

    /// Rejection and revocation use cancellation. Stopping an already claimed
    /// effect needs a separate execution-time authority check and device stop.
    pub fn cancel(&mut self, scope: &Scope) -> Result<(), Error> {
        if &self.scope != scope {
            return Err(Error::WrongScope);
        }
        self.text.clear();
        self.question.clear();
        self.stage = Stage::Cancelled;
        Ok(())
    }
}

/// The request sent back to the AI that wrote the answer. The previous answer is shortened
/// when needed so the whole request stays within the usual text limit.
fn revision_prompt(question: &str, answer: &str, instruction: &str) -> Result<String, Error> {
    let head = format!(
        "A parent reviewed your answer to this question and asked for a different one.\n\nQuestion:\n{question}\n\nYour previous answer:\n"
    );
    let tail = format!(
        "\n\nThe parent's instruction:\n{instruction}\n\nWrite a new answer to the question that follows the instruction."
    );
    let room = MAX_TEXT_BYTES
        .checked_sub(head.len() + tail.len())
        .ok_or(Error::Invalid)?;
    let mut end = answer.len().min(room);
    while !answer.is_char_boundary(end) {
        end -= 1;
    }
    let prompt = format!("{head}{}{tail}", &answer[..end]);
    validate_text(&prompt)?;
    Ok(prompt)
}

/// Family rule: a child's request is answered by on-device AI first and is never sent to a
/// cloud AI by the hub on its own; only a parent's explicit choice may send it to the cloud.
/// A request whose asker is unknown counts as a child's.
pub fn is_child_request(turn: &Turn) -> bool {
    matches!(turn.origin.role, AskerRole::Child | AskerRole::Unspecified)
}

fn validate_text(text: &str) -> Result<(), Error> {
    if text.trim().is_empty()
        || text.len() > MAX_TEXT_BYTES
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
