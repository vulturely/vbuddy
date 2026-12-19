//! Homework a parent asks the FamBuddy's on-device AI to write. It goes back to the
//! parent's app to review and save; it is never spoken and never reaches a child first.
use super::{actions::Expected, Error};
use serde::Deserialize;
use std::time::Duration;

/// The most questions one draft may have.
pub const MAX_QUESTIONS: u32 = 10;
/// The longest draft, in tokens: ten short questions with answers fit comfortably.
pub const MAX_TOKENS: u32 = 700;
/// How long the on-device AI may take for a draft, waiting for its turn included: the
/// whole `MAX_TOKENS` at the measured 5.8 tokens/s writing speed takes about 120 seconds.
pub const TIME_BUDGET: Duration = Duration::from_secs(150);
/// The instructions sent with a homework request. The reply is held to `schema()`.
pub const PROMPT: &str = "You write homework for a child, for a parent to review before the child sees it. \
Write clear, age-appropriate questions about the subject and topic given, each with its short correct answer. \
Write every arithmetic question as a plain calculation with digits and symbols, such as \"What is 7 + 13?\", and its answer as just the number. \
Use only safe, kind content suitable for children. \
Never include names, addresses, schools, phone numbers or any other personal details. \
Reply with JSON only: {\"title\": short homework title, \"questions\": [{\"question\": ..., \"answer\": ...}]}.";

/// What a parent asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub subject: String,
    pub topic: String,
    pub context: String,
    pub grade: String,
    pub question_count: u32,
}
impl Request {
    /// Checked before the model is asked: a subject, sane lengths and 1 to `MAX_QUESTIONS`.
    pub fn validate(&self) -> Result<(), Error> {
        let short = |text: &str, limit: usize| text.chars().count() <= limit;
        if self.subject.trim().is_empty()
            || !short(&self.subject, 80)
            || !short(&self.topic, 200)
            || !short(&self.context, 2000)
            || !short(&self.grade, 40)
            || !(1..=MAX_QUESTIONS).contains(&self.question_count)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    /// The request as the model reads it.
    pub fn message(&self) -> String {
        let mut message = format!(
            "Subject: {}\nTopic: {}\nNumber of questions: {}",
            self.subject.trim(),
            if self.topic.trim().is_empty() {
                self.subject.trim()
            } else {
                self.topic.trim()
            },
            self.question_count
        );
        if !self.grade.trim().is_empty() {
            message.push_str(&format!("\nGrade: {}", self.grade.trim()));
        }
        if !self.context.trim().is_empty() {
            message.push_str(&format!("\nWhat to cover: {}", self.context.trim()));
        }
        message
    }
}

/// One question and its answer.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Question {
    pub question: String,
    pub answer: String,
}
/// A draft for the parent to review.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Draft {
    pub title: String,
    pub questions: Vec<Question>,
}

/// The JSON schema the on-device model's reply is held to.
pub fn schema(count: u32) -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "title": {"type": "string", "maxLength": 120},
            "questions": {
                "type": "array",
                "minItems": 1,
                "maxItems": count.clamp(1, MAX_QUESTIONS),
                "items": {
                    "type": "object",
                    "properties": {
                        "question": {"type": "string", "maxLength": 400},
                        "answer": {"type": "string", "maxLength": 200}
                    },
                    "required": ["question", "answer"]
                }
            }
        },
        "required": ["title", "questions"]
    })
}

/// The draft in a model's reply. Blank questions are dropped and the draft is cut to the
/// count asked for; a reply that is not such JSON, or has no question left, is no draft.
pub fn parse(reply: &str, request: &Request) -> Result<Draft, Error> {
    let json = reply
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    let mut draft: Draft = serde_json::from_str(json).map_err(|_| Error::Provider)?;
    draft.title = draft.title.trim().chars().take(120).collect();
    if draft.title.is_empty() {
        draft.title = format!("{} homework", request.subject.trim());
    }
    draft.questions = draft
        .questions
        .into_iter()
        .map(|question| Question {
            question: question.question.trim().chars().take(400).collect(),
            answer: question.answer.trim().chars().take(200).collect(),
        })
        .filter(|question| !question.question.is_empty())
        .take(usize::try_from(request.question_count).unwrap_or(0))
        .map(checked)
        .collect();
    if draft.questions.is_empty() {
        return Err(Error::Provider);
    }
    Ok(draft)
}

/// A small model gets arithmetic wrong ("7 + 13 = 15") and pads answers ("1 + 9 = 10"),
/// so a calculation's answer is worked out exactly. A right answer that is just a number
/// or fraction ("10", "3/4") is kept as written; anything else becomes the exact number.
fn checked(mut question: Question) -> Question {
    let exact = Expected::of(&question.question).or_else(|| Expected::of_page(&question.question));
    if let Some(exact) = exact {
        let bare = !question.answer.is_empty()
            && question
                .answer
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '/' | '.' | '-' | ','));
        if !(bare && exact.agrees(&question.answer)) {
            if let Some(written) = exact.written() {
                question.answer = written;
            }
        }
    }
    question
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(count: u32) -> Request {
        Request {
            subject: "Math".into(),
            topic: "Fractions".into(),
            context: "halves and quarters".into(),
            grade: "Grade 3".into(),
            question_count: count,
        }
    }

    #[test]
    fn a_request_needs_a_subject_sane_lengths_and_a_sensible_count() {
        assert!(request(5).validate().is_ok());
        for bad in [
            Request {
                subject: " ".into(),
                ..request(5)
            },
            Request {
                subject: "x".repeat(81),
                ..request(5)
            },
            Request {
                context: "x".repeat(2001),
                ..request(5)
            },
            request(0),
            request(MAX_QUESTIONS + 1),
        ] {
            assert!(matches!(bad.validate(), Err(Error::Invalid)));
        }
        let message = request(3).message();
        assert!(message.contains("Subject: Math") && message.contains("Number of questions: 3"));
        assert!(message.contains("Grade: Grade 3") && message.contains("What to cover: halves"));
        let plain = Request {
            topic: String::new(),
            context: String::new(),
            grade: String::new(),
            ..request(2)
        };
        assert!(plain.message().contains("Topic: Math") && !plain.message().contains("Grade"));
    }

    #[test]
    fn a_reply_becomes_a_tidy_draft_or_no_draft() {
        let reply = r#"```json
        {"title": "  ", "questions": [
            {"question": " 1/2 + 1/4? ", "answer": " 3/4 "},
            {"question": "", "answer": "dropped"},
            {"question": "1/4 of 8?", "answer": "2"},
            {"question": "extra", "answer": "cut"}
        ]}
        ```"#;
        let draft = parse(reply, &request(2)).unwrap();
        assert_eq!(draft.title, "Math homework");
        assert_eq!(
            draft.questions,
            vec![
                Question {
                    question: "1/2 + 1/4?".into(),
                    answer: "3/4".into()
                },
                Question {
                    question: "1/4 of 8?".into(),
                    answer: "2".into()
                }
            ]
        );
        for bad in [
            "not json",
            r#"{"title": "T", "questions": []}"#,
            r#"{"title": "T", "questions": [{"question": " ", "answer": "a"}]}"#,
        ] {
            assert!(matches!(parse(bad, &request(2)), Err(Error::Provider)));
        }
        assert_eq!(schema(50)["properties"]["questions"]["maxItems"], 10);
    }

    #[test]
    fn arithmetic_answers_are_worked_out_exactly_and_others_are_kept() {
        let reply = r#"{"title": "Adding", "questions": [
            {"question": "What is 7 + 13?", "answer": "15"},
            {"question": "What is 9 + 9?", "answer": "18"},
            {"question": "What is 5 + 5?", "answer": "5 + 5 = 10"},
            {"question": "What is 1/2 + 1/4?", "answer": "3/4"},
            {"question": "12 - 5 =", "answer": "The answer is 8"},
            {"question": "What is 1 / 4?", "answer": ""},
            {"question": "What is 1 / 3?", "answer": "0.33"},
            {"question": "Which is bigger, 7 or 13?", "answer": "13"},
            {"question": "Name a shape with three sides.", "answer": "triangle"}
        ]}"#;
        let answers: Vec<_> = parse(reply, &request(10))
            .unwrap()
            .questions
            .into_iter()
            .map(|question| question.answer)
            .collect();
        assert_eq!(
            answers,
            ["20", "18", "10", "3/4", "7", "0.25", "0.33", "13", "triangle"],
            "arithmetic answers are just the exact number; other answers are kept"
        );
    }
}
