//! Reading a page held up to the camera: "read this" becomes an answer that is the text
//! itself and waits for approval; "help me with this" becomes a question routed like any
//! other, with the child rule and the arithmetic check. Gated by the camera and the
//! On-device AI license.
use super::*;
use crate::domain::actions::reading::{help_question, ReadingTask};

const PAGE: &str = "The cat sat on the mat.";

async fn camera(h: &Household, f: &Fixture, enabled: bool) {
    parent(
        h,
        f,
        ParentCommand::ConfigureCamera {
            device: f.device,
            enabled,
        },
    )
    .await
    .unwrap();
}

/// What the device sends after reading a page for this voice.
async fn read(
    f: &Fixture,
    speaker: Uuid,
    request: &str,
    task: ReadingTask,
    page: &str,
) -> Result<Uuid, Error> {
    let turn = Uuid::new_v4();
    f.hub
        .device(
            &f.token,
            DeviceCommand::Read {
                speaker,
                turn,
                session: Uuid::new_v4(),
                text: request.into(),
                task,
                page: page.into(),
            },
        )
        .await
        .map(|_| turn)
}

#[tokio::test]
async fn a_page_read_out_is_the_answer_and_waits_for_a_parent_s_approval() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Answer).await;
    camera(&h, &f, true).await;
    let id = read(&f, f.child, "Read this", ReadingTask::ReadOut, PAGE)
        .await
        .unwrap();
    let pending = view(&h, &f, id).await.unwrap();
    assert_eq!(pending.stage, Stage::AnswerPending);
    assert_eq!(pending.text, PAGE);
    assert_eq!(pending.answered_by, AnswerSource::Local);
    assert_eq!(pending.destination, "Read from the camera");
    // No AI is asked, and nothing is spoken before a parent approves.
    assert!(h.local.asked().is_empty());
    assert!(h.cloud.asked().is_empty());
    assert_eq!(spoken(&h, &f).await, None);
    parent(
        &h,
        &f,
        ParentCommand::Approve {
            device: f.device,
            turn: id,
            review: pending.review.unwrap(),
        },
    )
    .await
    .unwrap();
    assert_eq!(spoken(&h, &f).await.as_deref(), Some(PAGE));
}

#[tokio::test]
async fn reading_needs_the_camera_on_and_a_license_with_on_device_ai() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Answer).await;
    let attempt = || read(&f, f.child, "read this", ReadingTask::ReadOut, PAGE);
    // The camera is off by default.
    assert!(matches!(attempt().await, Err(Error::Forbidden)));
    camera(&h, &f, true).await;
    assert!(attempt().await.is_ok());
    // Without On-device AI.
    license(&h, &f, &[license::LIVE_CAMERA]).await;
    assert!(matches!(
        attempt().await,
        Err(Error::Unlicensed(license::Feature::OnDeviceAi))
    ));
    // Without Live camera the camera reads as off.
    license(&h, &f, &[license::ON_DEVICE_AI]).await;
    assert!(matches!(attempt().await, Err(Error::Forbidden)));
    license(&h, &f, &[license::ON_DEVICE_AI, license::LIVE_CAMERA]).await;
    assert!(attempt().await.is_ok());
    camera(&h, &f, false).await;
    assert!(matches!(attempt().await, Err(Error::Forbidden)));
}

#[tokio::test]
async fn only_a_reading_phrase_with_cleaned_readable_text_is_accepted() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Answer).await;
    camera(&h, &f, true).await;
    for (request, task, page) in [
        // Not a reading phrase, or the other task.
        ("why is the sky blue", ReadingTask::ReadOut, PAGE),
        ("read this", ReadingTask::Help, PAGE),
        ("solve this", ReadingTask::ReadOut, PAGE),
        // Not the cleaned text, or nothing worth saying.
        ("read this", ReadingTask::ReadOut, "The cat\nsat."),
        ("read this", ReadingTask::ReadOut, "a ~~ |"),
        ("read this", ReadingTask::ReadOut, "!!"),
        ("read this", ReadingTask::ReadOut, ""),
        ("read this", ReadingTask::ReadOut, &"word ".repeat(200)),
    ] {
        assert!(
            matches!(
                read(&f, f.child, request, task, page).await,
                Err(Error::Invalid)
            ),
            "{request} {page}"
        );
    }
    // An unknown voice cannot ask.
    assert!(matches!(
        read(&f, Uuid::new_v4(), "read this", ReadingTask::ReadOut, PAGE).await,
        Err(Error::Forbidden)
    ));
    assert!(list(&h, &f).await.turns.is_empty());
}

#[tokio::test]
async fn help_with_a_page_follows_the_child_rule_and_checks_arithmetic() {
    // Right: the on-device answer waits for approval.
    let f = fixture().await;
    let h = household(&f, Behaviour::Say("Take away 3 and halve it: x is 2.")).await;
    camera(&h, &f, true).await;
    let id = read(&f, f.child, "solve this", ReadingTask::Help, "2x + 3 = 7")
        .await
        .unwrap();
    let question = view(&h, &f, id).await.unwrap();
    assert_eq!(question.stage, Stage::QuestionPending);
    assert_eq!(question.text, help_question("solve this", "2x + 3 = 7"));
    assert_eq!(question.text, "Solve this.\n\nThe page says:\n2x + 3 = 7");
    let answered = approve(&h, &f, id).await.unwrap();
    assert_eq!(answered.stage, Stage::AnswerPending);
    assert_eq!(answered.answered_by, AnswerSource::Local);
    assert_eq!(h.local.asked(), [question.text.as_str()]);

    // Wrong arithmetic for a child: the fixed reply, and the question waits for a parent.
    let f = fixture().await;
    let h = household(&f, Behaviour::Say("x is 3.")).await;
    camera(&h, &f, true).await;
    let id = read(
        &f,
        f.child,
        "help me with this",
        ReadingTask::Help,
        "2x + 3 = 7",
    )
    .await
    .unwrap();
    assert_eq!(approve(&h, &f, id).await.unwrap().stage, Stage::NeedsParent);
    assert_eq!(spoken(&h, &f).await.as_deref(), Some(FIXED_REPLY));
    assert!(h.cloud.asked().is_empty());

    // A child's request the on-device AI cannot answer never goes to the cloud.
    let f = fixture().await;
    let h = household(&f, Behaviour::Unsure).await;
    camera(&h, &f, true).await;
    mode(&h, &f, AiMode::CloudOnly).await;
    let id = read(
        &f,
        f.child,
        "what is the answer to this",
        ReadingTask::Help,
        PAGE,
    )
    .await
    .unwrap();
    assert_eq!(approve(&h, &f, id).await.unwrap().stage, Stage::NeedsParent);
    assert!(h.cloud.asked().is_empty());
}

#[tokio::test]
async fn a_parent_s_help_with_a_page_follows_the_ai_mode() {
    let f = fixture().await;
    let h = household(&f, Behaviour::Say("37 times 48 is 1,767.")).await;
    camera(&h, &f, true).await;
    // Local first: wrong arithmetic on the device, so the cloud answers.
    let id = read(&f, f.speaker, "solve this", ReadingTask::Help, "37 x 48 =")
        .await
        .unwrap();
    let answered = approve(&h, &f, id).await.unwrap();
    assert_eq!(answered.answered_by, AnswerSource::Provider);
    assert_eq!(h.local.asked().len(), 1);
    assert_eq!(
        h.cloud.asked(),
        ["Solve this.\n\nThe page says:\n37 x 48 ="]
    );
    // Cloud only: the on-device AI is not asked.
    mode(&h, &f, AiMode::CloudOnly).await;
    let id = read(&f, f.speaker, "help me with this", ReadingTask::Help, PAGE)
        .await
        .unwrap();
    let answered = approve(&h, &f, id).await.unwrap();
    assert_eq!(answered.answered_by, AnswerSource::Provider);
    assert_eq!(h.local.asked().len(), 1);
}
