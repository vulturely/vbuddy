use super::*;
use crate::domain::asker::{AnswerSource, AskerRole, Origin};
use crate::domain::conversation::Exchange;

fn fixture() -> (Turn, Scope, DateTime<Utc>) {
    let now = Utc::now();
    let scope = Scope {
        family: Uuid::new_v4(),
        speaker: Uuid::new_v4(),
        device: Uuid::new_v4(),
        session: Uuid::new_v4(),
        turn: Uuid::new_v4(),
        destination_revision: Uuid::new_v4(),
    };
    let turn = Turn::new(
        scope.clone(),
        "Why is the sky blue?".into(),
        now,
        now + Duration::minutes(5),
    )
    .unwrap();
    (turn, scope, now)
}

fn approve(turn: &mut Turn, scope: &Scope, now: DateTime<Utc>) {
    let review = turn.review(scope, now).unwrap().id;
    turn.approve(scope, &review, now).unwrap();
}

fn answer_pending(turn: &mut Turn, scope: &Scope, now: DateTime<Utc>) {
    approve(turn, scope, now);
    turn.claim_question(scope, now).unwrap();
    turn.receive_answer(
        scope,
        "Sunlight scatters in the atmosphere.".into(),
        AnswerSource::Provider,
        now,
    )
    .unwrap();
}

#[test]
fn both_effects_require_separate_approvals_and_are_consumed_once() {
    let (mut turn, scope, now) = fixture();
    assert!(matches!(
        turn.claim_question(&scope, now),
        Err(Error::InvalidTransition)
    ));
    assert!(matches!(
        turn.claim_playback(&scope, now),
        Err(Error::InvalidTransition)
    ));
    let question_review = turn.review(&scope, now).unwrap().id;
    turn.approve(&scope, &question_review, now).unwrap();
    assert!(turn.approve(&scope, &question_review, now).is_err());
    let question = turn.claim_question(&scope, now).unwrap();
    assert_eq!(question.text, "Why is the sky blue?");
    assert_eq!(question.scope, scope);
    assert_eq!(question.expires_at, now + Duration::minutes(5));
    assert!(turn.claim_question(&scope, now).is_err());
    assert!(turn.claim_playback(&scope, now).is_err());
    turn.receive_answer(
        &scope,
        "Because of scattering.".into(),
        AnswerSource::Provider,
        now,
    )
    .unwrap();
    assert!(turn
        .receive_answer(&scope, "Replacement".into(), AnswerSource::Provider, now)
        .is_err());
    assert!(turn.claim_playback(&scope, now).is_err());
    assert_eq!(
        turn.approve(&scope, &question_review, now),
        Err(Error::StaleReview)
    );
    approve(&mut turn, &scope, now);
    assert_eq!(
        turn.claim_playback(&scope, now).unwrap().text,
        "Because of scattering."
    );
    assert_eq!(turn.stage(), Stage::PlaybackClaimed);
    assert!(turn.claim_playback(&scope, now).is_err());
}

#[test]
fn question_and_answer_edits_invalidate_approval_even_when_text_is_restored() {
    for answer in [false, true] {
        let (mut turn, scope, now) = fixture();
        if answer {
            answer_pending(&mut turn, &scope, now);
        }
        let review = turn.review(&scope, now).unwrap();
        let old_text = review.text.to_owned();
        let old_id = review.id;
        turn.approve(&scope, &old_id, now).unwrap();
        turn.edit(&scope, "Revised text".into(), now).unwrap();
        assert!(turn.claim_question(&scope, now).is_err());
        assert!(turn.claim_playback(&scope, now).is_err());
        turn.edit(&scope, old_text.clone(), now).unwrap();
        assert_eq!(turn.approve(&scope, &old_id, now), Err(Error::StaleReview));
        approve(&mut turn, &scope, now);
        let effect = if answer {
            turn.claim_playback(&scope, now)
        } else {
            turn.claim_question(&scope, now)
        }
        .unwrap();
        assert_eq!(effect.text, old_text);
    }
}

#[test]
fn every_scope_field_is_bound_to_review_and_execution() {
    for field in 0..6 {
        let (mut turn, scope, now) = fixture();
        let receipt = turn.review(&scope, now).unwrap().id;
        let mut other = scope.clone();
        match field {
            0 => other.family = Uuid::new_v4(),
            1 => other.speaker = Uuid::new_v4(),
            2 => other.device = Uuid::new_v4(),
            3 => other.session = Uuid::new_v4(),
            4 => other.turn = Uuid::new_v4(),
            _ => other.destination_revision = Uuid::new_v4(),
        }
        assert!(matches!(turn.review(&other, now), Err(Error::WrongScope)));
        assert_eq!(turn.approve(&other, &receipt, now), Err(Error::WrongScope));
        assert_eq!(
            turn.edit(&other, "Changed".into(), now),
            Err(Error::WrongScope)
        );
        assert_eq!(turn.cancel(&other), Err(Error::WrongScope));
        let mut other_turn = Turn::new(
            other.clone(),
            "Why is the sky blue?".into(),
            now,
            now + Duration::minutes(5),
        )
        .unwrap();
        assert_eq!(
            other_turn.approve(&other, &receipt, now),
            Err(Error::StaleReview)
        );
        approve(&mut turn, &scope, now);
        assert!(matches!(
            turn.claim_question(&other, now),
            Err(Error::WrongScope)
        ));
        turn.claim_question(&scope, now).unwrap();
        assert_eq!(
            turn.receive_answer(&other, "Answer".into(), AnswerSource::Provider, now),
            Err(Error::WrongScope)
        );
        turn.receive_answer(&scope, "Answer".into(), AnswerSource::Provider, now)
            .unwrap();
        approve(&mut turn, &scope, now);
        assert!(matches!(
            turn.claim_playback(&other, now),
            Err(Error::WrongScope)
        ));
    }
}

#[test]
fn expiry_is_exclusive_for_every_stage_and_does_not_block_cancellation() {
    for stage in 0..5 {
        let (mut turn, scope, now) = fixture();
        let expires = now + Duration::minutes(5);
        let receipt = turn.review(&scope, now).unwrap().id;
        if stage >= 1 {
            approve(&mut turn, &scope, now);
        }
        if stage >= 2 {
            turn.claim_question(&scope, now).unwrap();
        }
        if stage >= 3 {
            turn.receive_answer(&scope, "Answer".into(), AnswerSource::Provider, now)
                .unwrap();
        }
        if stage >= 4 {
            approve(&mut turn, &scope, now);
        }
        assert!(matches!(turn.review(&scope, expires), Err(Error::Expired)));
        assert_eq!(turn.approve(&scope, &receipt, expires), Err(Error::Expired));
        assert_eq!(
            turn.edit(&scope, "Edit".into(), expires),
            Err(Error::Expired)
        );
        assert!(matches!(
            turn.claim_question(&scope, expires),
            Err(Error::Expired)
        ));
        assert_eq!(
            turn.receive_answer(&scope, "Late".into(), AnswerSource::Provider, expires),
            Err(Error::Expired)
        );
        assert!(matches!(
            turn.claim_playback(&scope, expires),
            Err(Error::Expired)
        ));
        turn.cancel(&scope).unwrap();
        assert_eq!(turn.stage(), Stage::Cancelled);
        assert!(turn.text.is_empty());
    }
}

#[test]
fn cancellation_is_terminal_and_late_answers_cannot_restore_access() {
    for stage in 0..5 {
        let (mut turn, scope, now) = fixture();
        let receipt = turn.review(&scope, now).unwrap().id;
        if stage >= 1 {
            approve(&mut turn, &scope, now);
        }
        if stage >= 2 {
            turn.claim_question(&scope, now).unwrap();
        }
        if stage >= 3 {
            turn.receive_answer(&scope, "Answer".into(), AnswerSource::Provider, now)
                .unwrap();
        }
        if stage >= 4 {
            approve(&mut turn, &scope, now);
        }
        turn.cancel(&scope).unwrap();
        turn.cancel(&scope).unwrap();
        assert!(turn.text.is_empty());
        assert!(turn.review(&scope, now).is_err());
        assert!(turn.approve(&scope, &receipt, now).is_err());
        assert!(turn.edit(&scope, "Edit".into(), now).is_err());
        assert!(turn
            .receive_answer(&scope, "Late".into(), AnswerSource::Provider, now)
            .is_err());
        assert!(turn.claim_question(&scope, now).is_err());
        assert!(turn.claim_playback(&scope, now).is_err());
    }
}

#[test]
fn invalid_input_leaves_existing_review_unchanged() {
    let (mut turn, scope, now) = fixture();
    let id = turn.review(&scope, now).unwrap().id;
    for invalid in [
        "".to_owned(),
        " \n\t".into(),
        "x".repeat(MAX_TEXT_BYTES + 1),
        "text\u{1b}[2J".into(),
    ] {
        assert!(Turn::new(
            scope.clone(),
            invalid.clone(),
            now,
            now + Duration::minutes(1)
        )
        .is_err());
        assert_eq!(turn.edit(&scope, invalid, now), Err(Error::Invalid));
        assert_eq!(turn.review(&scope, now).unwrap().id, id);
    }
    for expiry in [now, now - Duration::seconds(1), now + Duration::minutes(6)] {
        assert!(Turn::new(scope.clone(), "Question".into(), now, expiry).is_err());
    }
    let mut invalid_scope = scope.clone();
    invalid_scope.device = Uuid::nil();
    assert!(Turn::new(
        invalid_scope,
        "Question".into(),
        now,
        now + Duration::minutes(1)
    )
    .is_err());
    // An unrecognized voice (nil speaker) may ask; every other id must be set.
    let mut unrecognized = scope.clone();
    unrecognized.speaker = Uuid::nil();
    assert!(Turn::new(
        unrecognized,
        "Question".into(),
        now,
        now + Duration::minutes(1)
    )
    .is_ok());
    turn.edit(&scope, "  Exact bytes?\n\tYes.  ".into(), now)
        .unwrap();
    approve(&mut turn, &scope, now);
    assert_eq!(
        turn.claim_question(&scope, now).unwrap().text,
        "  Exact bytes?\n\tYes.  "
    );
    assert!(turn.edit(&scope, "Too late".into(), now).is_err());
    assert_eq!(
        turn.receive_answer(&scope, "".into(), AnswerSource::Provider, now),
        Err(Error::Invalid)
    );
    assert_eq!(turn.stage(), Stage::AwaitingAnswer);
}

#[test]
fn expiry_and_exact_text_are_part_of_the_review_identity() {
    let (turn, scope, now) = fixture();
    let id = turn.review(&scope, now).unwrap().id;
    let mut fractional = Turn::new(
        scope.clone(),
        "Why is the sky blue?".into(),
        now,
        now + Duration::minutes(5) - Duration::nanoseconds(1),
    )
    .unwrap();
    assert_eq!(
        fractional.approve(&scope, &id, now),
        Err(Error::StaleReview)
    );
    for (text, seconds) in [
        ("Why is the sky blue?", 299),
        ("Why is the sky blue? ", 300),
    ] {
        let mut other = Turn::new(
            scope.clone(),
            text.into(),
            now,
            now + Duration::seconds(seconds),
        )
        .unwrap();
        assert_eq!(other.approve(&scope, &id, now), Err(Error::StaleReview));
    }
}

#[test]
fn parent_device_questions_keep_their_text_while_waiting_for_an_answer() {
    let (mut turn, scope, now) = fixture();
    assert_eq!(
        turn.await_parent_answer(&scope, now),
        Err(Error::InvalidTransition)
    );
    approve(&mut turn, &scope, now);
    turn.await_parent_answer(&scope, now).unwrap();
    assert_eq!(turn.stage(), Stage::AwaitingAnswer);
    assert_eq!(turn.awaiting_question(), Some("Why is the sky blue?"));
    turn.receive_answer(
        &scope,
        "Light scatters.".into(),
        AnswerSource::Provider,
        now,
    )
    .unwrap();
    assert_eq!(turn.awaiting_question(), None);
}

#[test]
fn the_question_is_kept_through_edits_answers_and_playback_and_forgotten_when_cancelled() {
    let (mut turn, scope, now) = fixture();
    assert_eq!(turn.question, "Why is the sky blue?");
    turn.edit(&scope, "Why is the sea blue?".into(), now)
        .unwrap();
    assert_eq!(turn.question, "Why is the sea blue?");
    answer_pending(&mut turn, &scope, now);
    assert_eq!(turn.question, "Why is the sea blue?");
    assert_eq!(turn.answered_by(), AnswerSource::Provider);
    // Editing the answer keeps the question and makes the parent its author.
    turn.edit(&scope, "Water absorbs red light.".into(), now)
        .unwrap();
    assert_eq!(turn.question, "Why is the sea blue?");
    assert_eq!(turn.answered_by(), AnswerSource::Parent);
    approve(&mut turn, &scope, now);
    assert_eq!(turn.approved_answer(), Some("Water absorbs red light."));
    assert_eq!(
        turn.exchange(),
        Some(Exchange {
            question: "Why is the sea blue?".into(),
            answer: "Water absorbs red light.".into(),
        })
    );
    let effect = turn.claim_playback(&scope, now).unwrap();
    assert_eq!(effect.text, "Water absorbs red light.");
    // Parents see what is being said; the stored turn is erased when it completes.
    assert_eq!(turn.question, "Why is the sea blue?");
    assert_eq!(turn.approved_answer(), Some("Water absorbs red light."));
    assert_eq!(
        turn.exchange(),
        None,
        "an exchange is kept once, before playback"
    );
    assert!(turn.claim_playback(&scope, now).is_err());
    let (mut cancelled, scope, now) = fixture();
    answer_pending(&mut cancelled, &scope, now);
    cancelled.cancel(&scope).unwrap();
    assert!(cancelled.question.is_empty());
}

#[test]
fn turns_stored_before_questions_and_origins_were_kept_still_load() {
    let (turn, scope, now) = fixture();
    let mut stored = serde_json::to_value(&turn).unwrap();
    let body = stored.as_object_mut().unwrap();
    for field in ["question", "origin", "answered_by"] {
        assert!(body.remove(field).is_some());
    }
    let mut old: Turn = serde_json::from_value(stored).unwrap();
    assert_eq!(old.origin(), &Origin::default());
    assert_eq!(old.answered_by(), AnswerSource::Unspecified);
    assert!(is_child_request(&old));
    // The same review still approves it, and its answer can be reviewed as before,
    // but without the question there is nothing to ask a different answer to.
    assert_eq!(
        old.review(&scope, now).unwrap().id,
        turn.review(&scope, now).unwrap().id
    );
    answer_pending(&mut old, &scope, now);
    assert_eq!(
        old.revise(&scope, "Shorter, please.", now),
        Err(Error::InvalidTransition)
    );
}

#[test]
fn revise_asks_again_with_the_question_answer_and_instruction_only_from_a_pending_answer() {
    let (mut turn, scope, now) = fixture();
    assert_eq!(
        turn.revise(&scope, "Shorter.", now),
        Err(Error::InvalidTransition)
    );
    answer_pending(&mut turn, &scope, now);
    let old = turn.review(&scope, now).unwrap().id;
    let other = Scope {
        turn: Uuid::new_v4(),
        ..scope.clone()
    };
    assert_eq!(turn.revise(&other, "Shorter.", now), Err(Error::WrongScope));
    turn.revise(&scope, "  Make it shorter for a six-year-old.  ", now)
        .unwrap();
    assert_eq!(turn.stage(), Stage::QuestionApproved);
    // The old receipt cannot approve anything any more.
    assert!(turn.approve(&scope, &old, now).is_err());
    let request = turn.claim_question(&scope, now).unwrap();
    assert_eq!(request.scope, scope);
    assert!(request.text.contains("Question:\nWhy is the sky blue?"));
    assert!(request
        .text
        .contains("Your previous answer:\nSunlight scatters in the atmosphere."));
    assert!(request
        .text
        .contains("instruction:\nMake it shorter for a six-year-old.\n"));
    assert_eq!(turn.stage(), Stage::AwaitingAnswer);
    // A revision is answered and reviewed again like any answer.
    turn.receive_answer(
        &scope,
        "Air bends blue light.".into(),
        AnswerSource::Provider,
        now,
    )
    .unwrap();
    assert_eq!(turn.pending_approval(), Some(ApprovalKind::Answer));
    assert_eq!(turn.approve(&scope, &old, now), Err(Error::StaleReview));
    turn.revise(&scope, "Even shorter.", now).unwrap();
    assert_eq!(turn.question, "Why is the sky blue?");
    approve_revision_on_parent_device(&mut turn, &scope, now);
}

fn approve_revision_on_parent_device(turn: &mut Turn, scope: &Scope, now: DateTime<Utc>) {
    turn.await_parent_answer(scope, now).unwrap();
    let prompt = turn.awaiting_question().unwrap();
    assert!(prompt.contains("Your previous answer:\nAir bends blue light."));
    assert!(prompt.contains("instruction:\nEven shorter.\n"));
}

#[test]
fn revise_refuses_expired_turns_and_bad_instructions_without_changing_the_answer() {
    let (mut turn, scope, now) = fixture();
    answer_pending(&mut turn, &scope, now);
    let id = turn.review(&scope, now).unwrap().id;
    for instruction in [
        String::new(),
        "   ".into(),
        "é".repeat(501),
        "Shorter\u{1b}[2J".into(),
    ] {
        assert_eq!(turn.revise(&scope, &instruction, now), Err(Error::Invalid));
    }
    assert_eq!(
        turn.revise(&scope, "Shorter.", now + Duration::minutes(5)),
        Err(Error::Expired)
    );
    assert_eq!(turn.stage(), Stage::AnswerPending);
    assert_eq!(turn.review(&scope, now).unwrap().id, id);
    assert!(turn.revise(&scope, &"é".repeat(500), now).is_ok());
}

#[test]
fn a_long_answer_is_shortened_so_the_revision_stays_within_the_text_limit() {
    let (mut turn, scope, now) = fixture();
    approve(&mut turn, &scope, now);
    turn.claim_question(&scope, now).unwrap();
    turn.receive_answer(&scope, "é".repeat(4_000), AnswerSource::Provider, now)
        .unwrap();
    turn.revise(&scope, "Shorter.", now).unwrap();
    let request = turn.claim_question(&scope, now).unwrap().text;
    assert!(request.len() <= MAX_TEXT_BYTES);
    assert!(request.ends_with("follows the instruction."));
    // A question so long that nothing fits is refused.
    assert_eq!(
        revision_prompt(&"q".repeat(MAX_TEXT_BYTES), "a", "Shorter."),
        Err(Error::Invalid)
    );
}

#[test]
fn origins_are_recorded_and_unknown_or_child_askers_are_child_requests() {
    let (turn, _, _) = fixture();
    let child = turn.with_origin(Origin::voice(None));
    assert!(is_child_request(&child));
    let (turn, _, _) = fixture();
    let parent = turn.with_origin(Origin::parent_app());
    assert_eq!(parent.origin().role, AskerRole::Parent);
    assert!(!is_child_request(&parent));
    assert_eq!(parent.pending_approval(), Some(ApprovalKind::Question));
    let (mut approved, scope, now) = fixture();
    approve(&mut approved, &scope, now);
    assert_eq!(approved.pending_approval(), None);
}

#[test]
fn a_question_the_device_could_not_answer_waits_for_a_parent() {
    let (mut turn, scope, now) = fixture();
    // Only an approved question, or one claimed for an AI, can wait for a parent.
    assert!(matches!(
        turn.needs_parent(&scope, now),
        Err(Error::InvalidTransition)
    ));
    approve(&mut turn, &scope, now);
    let effect = turn.claim_question(&scope, now).unwrap();
    let later = now + Duration::minutes(4);
    turn.needs_parent(&scope, later).unwrap();
    assert_eq!(turn.stage(), Stage::NeedsParent);
    // Parents see the question and get a fresh turn lifetime; there is nothing to approve.
    assert_eq!(turn.awaiting_question(), Some("Why is the sky blue?"));
    assert_eq!(turn.expires_at(), later + Duration::minutes(5));
    assert!(turn.review(&scope, later).is_err());
    assert_eq!(turn.pending_approval(), Some(ApprovalKind::Question));
    assert!(turn.claim_question(&scope, later).is_err());
    assert!(turn.claim_playback(&scope, later).is_err());
    assert!(turn.revise(&scope, "Shorter.", later).is_err());
    assert!(turn.reroute(&scope, effect.text.clone(), later).is_err());
    // Asking the cloud approves the question again, for the provider in the scope.
    turn.ask_cloud(&scope, later).unwrap();
    assert_eq!(turn.stage(), Stage::QuestionApproved);
    assert!(turn.ask_cloud(&scope, later).is_err());
    let cloud = turn.claim_question(&scope, later).unwrap();
    assert_eq!(cloud.text, "Why is the sky blue?");
    turn.receive_answer(&scope, "Light scatters.".into(), AnswerSource::Cloud, later)
        .unwrap();
    assert_eq!(turn.answered_by(), AnswerSource::Cloud);
    assert_eq!(turn.pending_approval(), Some(ApprovalKind::Answer));
}

#[test]
fn a_parent_answers_edits_or_cancels_a_question_waiting_for_them() {
    let waiting = || {
        let (mut turn, scope, now) = fixture();
        approve(&mut turn, &scope, now);
        turn.needs_parent(&scope, now).unwrap();
        (turn, scope, now)
    };
    let (mut turn, scope, now) = waiting();
    turn.edit(&scope, "Ask me after dinner.".into(), now)
        .unwrap();
    assert_eq!(turn.stage(), Stage::AnswerPending);
    assert_eq!(turn.answered_by(), AnswerSource::Parent);
    assert!(turn.review(&scope, now).is_ok());
    let (mut turn, scope, now) = waiting();
    turn.receive_answer(
        &scope,
        "Light scatters.".into(),
        AnswerSource::ParentDevice,
        now,
    )
    .unwrap();
    assert_eq!(turn.stage(), Stage::AnswerPending);
    let (mut turn, scope, now) = waiting();
    turn.cancel(&scope).unwrap();
    assert_eq!(turn.stage(), Stage::Cancelled);
    assert!(turn.ask_cloud(&scope, now).is_err());
    // A question stored before questions were kept cannot wait for a parent.
    let (mut turn, scope, now) = fixture();
    approve(&mut turn, &scope, now);
    turn.question.clear();
    assert!(turn.needs_parent(&scope, now).is_err());
}

#[test]
fn a_parent_s_request_the_device_could_not_answer_is_approved_again_for_the_cloud() {
    let (mut turn, scope, now) = fixture();
    assert!(turn.reroute(&scope, "Why?".into(), now).is_err());
    approve(&mut turn, &scope, now);
    let effect = turn.claim_question(&scope, now).unwrap();
    assert!(turn.reroute(&scope, " ".into(), now).is_err());
    turn.reroute(&scope, effect.text, now).unwrap();
    assert_eq!(turn.stage(), Stage::QuestionApproved);
    assert_eq!(
        turn.claim_question(&scope, now).unwrap().text,
        "Why is the sky blue?"
    );
    // Expired turns go nowhere.
    let (mut turn, scope, now) = fixture();
    approve(&mut turn, &scope, now);
    turn.claim_question(&scope, now).unwrap();
    assert!(matches!(
        turn.needs_parent(&scope, now + Duration::minutes(6)),
        Err(Error::Expired)
    ));
}

#[test]
fn the_fixed_reply_is_ready_to_speak_with_only_the_fixed_sentence() {
    let (_, scope, now) = fixture();
    let mut reply = Turn::fixed_reply(scope.clone(), Origin::voice(None), now).unwrap();
    assert_eq!(reply.stage(), Stage::AnswerApproved);
    assert_eq!(reply.answered_by(), AnswerSource::Local);
    assert_eq!(reply.origin().role, AskerRole::Child);
    assert_eq!(reply.expires_at(), now + Duration::minutes(2));
    assert_eq!(reply.pending_approval(), None);
    // It is spoken once and cannot be sent back to an AI.
    let effect = Turn::fixed_reply(scope.clone(), Origin::default(), now)
        .unwrap()
        .claim_playback(&scope, now)
        .unwrap();
    assert_eq!(effect.text, crate::domain::local_ai::FIXED_REPLY);
    assert!(reply.revise(&scope, "Shorter.", now).is_err());
    reply.claim_playback(&scope, now).unwrap();
    assert!(reply.claim_playback(&scope, now).is_err());
}

#[test]
fn only_an_approved_answer_to_a_known_speakers_question_is_an_exchange() {
    let (mut turn, scope, now) = fixture();
    assert_eq!(
        turn.exchange(),
        None,
        "a question under review is no exchange"
    );
    answer_pending(&mut turn, &scope, now);
    assert_eq!(
        turn.exchange(),
        None,
        "an answer under review is no exchange"
    );
    assert_eq!(turn.approved_answer(), None);
    let (mut unknown, mut scope, now) = fixture();
    scope.speaker = Uuid::nil();
    unknown.scope.speaker = Uuid::nil();
    answer_pending(&mut unknown, &scope, now);
    approve(&mut unknown, &scope, now);
    assert_eq!(
        unknown.exchange(),
        None,
        "an unknown voice has no conversation"
    );
    let fixed = Turn::fixed_reply(fixture().1, Origin::default(), now).unwrap();
    assert_eq!(fixed.exchange(), None);
}

#[test]
fn an_announcement_is_approved_by_its_parent_and_answers_no_question() {
    let (_, scope, now) = fixture();
    let turn = Turn::announcement(
        scope.clone(),
        "Dinner is ready".into(),
        now,
        now + Duration::minutes(2),
    )
    .unwrap();
    assert_eq!(turn.stage(), Stage::AnswerApproved);
    assert_eq!(turn.approved_answer(), Some("Dinner is ready"));
    assert_eq!(turn.answered_by(), AnswerSource::Parent);
    assert_eq!(turn.origin(), &Origin::parent_app());
    assert!(turn.question().is_empty());
    assert_eq!(turn.exchange(), None);
    assert!(Turn::announcement(scope, " ".into(), now, now + Duration::minutes(2)).is_err());
}

#[test]
fn text_read_from_a_page_is_never_part_of_the_conversation() {
    let (_, scope, now) = fixture();
    let mut turn = Turn::read_out(
        scope.clone(),
        "Read this".into(),
        "Once upon a time".into(),
        now,
        now + Duration::minutes(5),
    )
    .unwrap();
    approve(&mut turn, &scope, now);
    assert_eq!(turn.stage(), Stage::AnswerApproved);
    assert_eq!(turn.exchange(), None);
    assert!(!turn.sent_away());
}

#[test]
fn an_answer_remembers_whether_its_question_left_the_device() {
    let (mut turn, scope, now) = fixture();
    answer_pending(&mut turn, &scope, now);
    assert!(turn.sent_away(), "a provider answered it");
    // A parent's edit keeps it: the question already went to the provider.
    turn.edit(&scope, "Water absorbs red light.".into(), now)
        .unwrap();
    assert!(turn.sent_away());
    let (mut local, scope, now) = fixture();
    approve(&mut local, &scope, now);
    local.claim_question(&scope, now).unwrap();
    local
        .receive_answer(&scope, "Light scatters.".into(), AnswerSource::Local, now)
        .unwrap();
    assert!(!local.sent_away());
}
