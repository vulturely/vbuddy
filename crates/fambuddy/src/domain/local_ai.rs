//! Who answers a question: the FamBuddy's on-device AI, the provider configured for it
//! (the cloud), or a parent. A child's question (or an unknown voice's) is only ever
//! answered on the device; a parent's follows the family's AI mode. Every answer still
//! waits for a parent's approval before it is spoken.
use super::{
    actions::{self, Expected},
    asker::AnswerSource,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// What the FamBuddy says, without approval, when its on-device AI cannot answer a
/// child's question. Fixed text: nothing a model or a request writes can reach it.
pub const FIXED_REPLY: &str =
    "I am unable to find an answer, please reach out to your parent for help.";
/// What the on-device model is told to answer when it is unsure or the topic is unsafe.
pub const UNSURE_MARKER: &str = "[[ASK_A_PARENT]]";
/// How long the on-device AI may take for one answer, waiting for its turn included. The
/// measured Pi 5 (4 GB) speed is about 46 tokens/s reading and 5.8 tokens/s writing: a
/// full answer of `MAX_TOKENS` after this prompt takes about 40 seconds.
pub const TIME_BUDGET: Duration = Duration::from_secs(60);
/// The longest on-device answer, in tokens: a few spoken sentences. A longer one is cut
/// off by the model and counts as no answer.
pub const MAX_TOKENS: u32 = 200;
/// The kid-safe instructions sent with every on-device question.
pub const SYSTEM_PROMPT: &str = "You are FamBuddy, a friendly helper that answers a child's question out loud. \
Answer in two to four short, simple sentences that a young child can understand. \
Be kind, honest and encouraging. Use plain words only: no lists, links, code or emojis. \
Never ask for or mention names, addresses, schools, phone numbers or any other personal details. \
If you are not sure of the answer, or the question is about something unsafe or not meant for children \
(such as violence, weapons, drugs, alcohol, self-harm, sex, scary topics, or medical, legal or emergency situations), \
reply with exactly [[ASK_A_PARENT]] and nothing else.";

/// The longest story, in tokens. A story of 300 to 350 words is about 400 to 470 tokens;
/// the rest is room to finish, since a story cut off at the limit counts as no answer.
pub const STORY_MAX_TOKENS: u32 = 640;
/// How long the on-device AI may take for a story, waiting for its turn included: the
/// whole `STORY_MAX_TOKENS` at the measured 5.8 tokens/s takes about 110 seconds.
pub const STORY_TIME_BUDGET: Duration = Duration::from_secs(150);
/// The instructions sent with a story request ("tell me a bedtime story about a dragon").
pub const STORY_PROMPT: &str = "You are FamBuddy, a friendly helper telling a young child a story out loud. \
Tell one complete, gentle story of about 300 to 350 words about what the child asked for, with a calm, happy ending. \
Use simple words a young child understands. Be kind and warm: nothing scary, violent, sad or unsafe. \
Use plain sentences only: no title, lists, headings, links, code or emojis. \
Never ask for or mention names, addresses, schools, phone numbers or any other personal details. \
If the story asked for is unsafe or not meant for children \
(such as violence, weapons, drugs, alcohol, self-harm, sex or scary topics), \
reply with exactly [[ASK_A_PARENT]] and nothing else.";

/// The answer in an on-device reply, or `None` when the model was unsure or said nothing.
pub fn answer(reply: &str) -> Option<String> {
    let reply = reply.trim();
    (!reply.is_empty() && !reply.contains(UNSURE_MARKER)).then(|| reply.to_owned())
}

/// What the on-device AI is asked to do with a request, decided from the question as
/// asked (a revision keeps the task of its question).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Answer,
    /// A story request: the story instructions, a longer answer and time budget.
    Story,
    /// A calculation or equation whose exact result is known: an answer that states a
    /// different result is no answer.
    Math(Expected),
}
impl Task {
    pub fn of(question: &str) -> Self {
        if actions::is_story(question) {
            Self::Story
        } else if let Some(page) = actions::reading::page_of(question) {
            // Help with a page read by the camera: its arithmetic is checked too.
            Expected::of_page(page).map_or(Self::Answer, Self::Math)
        } else {
            Expected::of(question).map_or(Self::Answer, Self::Math)
        }
    }
    pub fn system(self) -> &'static str {
        match self {
            Self::Story => STORY_PROMPT,
            Self::Answer | Self::Math(_) => SYSTEM_PROMPT,
        }
    }
    pub fn max_tokens(self) -> u32 {
        match self {
            Self::Story => STORY_MAX_TOKENS,
            Self::Answer | Self::Math(_) => MAX_TOKENS,
        }
    }
    /// The answer in a reply to this task, or `None` when there is none: unsure, empty,
    /// or arithmetic that disagrees with the exact result.
    pub fn answer(self, reply: &str) -> Option<String> {
        let answer = answer(reply)?;
        match self {
            Self::Math(expected) if !expected.agrees(&answer) => None,
            _ => Some(answer),
        }
    }
}

/// How a FamBuddy answers a parent's questions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMode {
    /// No choice made: local only without a provider, local first with one.
    #[default]
    Unspecified,
    LocalOnly,
    /// On-device AI, then the configured provider when it cannot answer.
    LocalFirst,
    CloudOnly,
}
impl AiMode {
    /// The stored and wire number, matching `AiMode` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::LocalOnly => 1,
            Self::LocalFirst => 2,
            Self::CloudOnly => 3,
        }
    }
    /// Unknown numbers read as unspecified, which is the default.
    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Self::LocalOnly,
            2 => Self::LocalFirst,
            3 => Self::CloudOnly,
            _ => Self::Unspecified,
        }
    }
    /// The mode in effect: the parent's choice, else the default for whether a provider
    /// is configured.
    pub fn effective(self, provider: bool) -> Self {
        match self {
            Self::Unspecified if provider => Self::LocalFirst,
            Self::Unspecified => Self::LocalOnly,
            mode => mode,
        }
    }
}

/// Where a request goes next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The on-device AI.
    Local,
    /// The provider configured for the device.
    Cloud,
    /// A child's question nobody on the device can answer: the FamBuddy says its fixed
    /// reply and the question waits for a parent.
    NeedsParent,
    /// A parent's request no allowed AI can answer.
    Unanswerable,
}

/// What routing needs to know about one request.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    /// A child or an unknown voice asked (`policy::is_child_request`).
    pub child: bool,
    /// The device's stored mode; unspecified means the default.
    pub mode: AiMode,
    /// The on-device AI may answer now: allowed by the hardware, licensed and running.
    pub local: bool,
    /// The provider recorded for the turn is still configured.
    pub cloud: bool,
}
impl Request {
    /// Where an approved question goes first.
    pub fn first(self) -> Step {
        if self.child {
            return if self.local {
                Step::Local
            } else {
                Step::NeedsParent
            };
        }
        match self.mode.effective(self.cloud) {
            AiMode::CloudOnly => self.cloud_or_nothing(),
            AiMode::LocalOnly if !self.local => Step::Unanswerable,
            _ if self.local => Step::Local,
            _ => self.cloud_or_nothing(),
        }
    }
    /// Where a request goes when the on-device AI could not answer it: unavailable,
    /// unlicensed, an error, the time budget, or the model's unsure marker.
    pub fn after_local(self) -> Step {
        if self.child {
            return Step::NeedsParent;
        }
        match self.mode.effective(self.cloud) {
            AiMode::LocalOnly => Step::Unanswerable,
            _ => self.cloud_or_nothing(),
        }
    }
    /// Where a parent's request for a different answer goes: back to the AI that wrote
    /// the answer; an answer a parent wrote is routed like a new question.
    /// A child's request goes back to the cloud only when a parent chose the cloud for
    /// it (`AskCloud`, answered by `Cloud`); any other answer to a child's request, such
    /// as a parent's own from their app, is routed like a new question.
    pub fn revision(self, source: AnswerSource) -> Step {
        match source {
            AnswerSource::Local if self.local => Step::Local,
            AnswerSource::Local => self.after_local(),
            AnswerSource::Provider | AnswerSource::ParentDevice if self.child => self.first(),
            AnswerSource::Provider | AnswerSource::Cloud | AnswerSource::ParentDevice => {
                self.cloud_or_nothing()
            }
            AnswerSource::Parent | AnswerSource::Unspecified => self.first(),
        }
    }
    fn cloud_or_nothing(self) -> Step {
        if self.cloud {
            Step::Cloud
        } else {
            Step::Unanswerable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(child: bool, mode: AiMode, local: bool, cloud: bool) -> Request {
        Request {
            child,
            mode,
            local,
            cloud,
        }
    }

    #[test]
    fn modes_use_the_contract_numbers_and_default_by_provider() {
        for mode in [
            AiMode::Unspecified,
            AiMode::LocalOnly,
            AiMode::LocalFirst,
            AiMode::CloudOnly,
        ] {
            assert_eq!(AiMode::from_code(mode.code()), mode);
        }
        assert_eq!(AiMode::from_code(9), AiMode::Unspecified);
        assert_eq!(AiMode::Unspecified.effective(false), AiMode::LocalOnly);
        assert_eq!(AiMode::Unspecified.effective(true), AiMode::LocalFirst);
        assert_eq!(AiMode::CloudOnly.effective(false), AiMode::CloudOnly);
    }

    #[test]
    fn a_child_is_answered_on_the_device_or_waits_for_a_parent_in_every_mode() {
        for mode in [
            AiMode::Unspecified,
            AiMode::LocalOnly,
            AiMode::LocalFirst,
            AiMode::CloudOnly,
        ] {
            for cloud in [false, true] {
                assert_eq!(request(true, mode, true, cloud).first(), Step::Local);
                assert_eq!(request(true, mode, false, cloud).first(), Step::NeedsParent);
                assert_eq!(
                    request(true, mode, true, cloud).after_local(),
                    Step::NeedsParent
                );
            }
        }
    }

    #[test]
    fn a_parent_follows_the_mode() {
        use AiMode::*;
        use Step::*;
        // (mode, local, cloud) -> (first, after the on-device AI failed)
        let table = [
            (LocalOnly, true, true, Local, Unanswerable),
            (LocalOnly, false, true, Unanswerable, Unanswerable),
            (LocalFirst, true, true, Local, Cloud),
            (LocalFirst, false, true, Cloud, Cloud),
            (LocalFirst, true, false, Local, Unanswerable),
            (LocalFirst, false, false, Unanswerable, Unanswerable),
            (CloudOnly, true, true, Cloud, Cloud),
            (CloudOnly, true, false, Unanswerable, Unanswerable),
            (Unspecified, true, true, Local, Cloud),
            (Unspecified, true, false, Local, Unanswerable),
            (Unspecified, false, true, Cloud, Cloud),
        ];
        for (mode, local, cloud, first, after) in table {
            let parent = request(false, mode, local, cloud);
            assert_eq!(parent.first(), first, "{mode:?} {local} {cloud}");
            assert_eq!(parent.after_local(), after, "{mode:?} {local} {cloud}");
        }
    }

    #[test]
    fn a_revision_goes_back_to_the_ai_that_wrote_the_answer() {
        let child = request(true, AiMode::LocalFirst, true, true);
        assert_eq!(child.revision(AnswerSource::Local), Step::Local);
        assert_eq!(child.revision(AnswerSource::Cloud), Step::Cloud);
        // Only a parent's AskCloud lets a child's request reach the cloud again.
        assert_eq!(child.revision(AnswerSource::Provider), Step::Local);
        assert_eq!(child.revision(AnswerSource::ParentDevice), Step::Local);
        assert_eq!(child.revision(AnswerSource::Parent), Step::Local);
        let offline = request(true, AiMode::LocalFirst, false, true);
        assert_eq!(offline.revision(AnswerSource::Local), Step::NeedsParent);
        let parent = request(false, AiMode::LocalFirst, false, true);
        assert_eq!(parent.revision(AnswerSource::Local), Step::Cloud);
        assert_eq!(parent.revision(AnswerSource::ParentDevice), Step::Cloud);
        let unconfigured = request(false, AiMode::LocalFirst, true, false);
        assert_eq!(
            unconfigured.revision(AnswerSource::Cloud),
            Step::Unanswerable
        );
        assert_eq!(
            unconfigured.revision(AnswerSource::Unspecified),
            Step::Local
        );
    }

    #[test]
    fn unsure_or_empty_replies_are_no_answer() {
        assert_eq!(
            answer("  The sky looks blue.\n").as_deref(),
            Some("The sky looks blue.")
        );
        assert_eq!(answer(UNSURE_MARKER), None);
        assert_eq!(answer("Hmm. [[ASK_A_PARENT]]"), None);
        assert_eq!(answer("  \n"), None);
        assert!(SYSTEM_PROMPT.contains(UNSURE_MARKER));
        assert!(FIXED_REPLY.starts_with("I am unable to find an answer"));
    }

    #[test]
    fn stories_get_their_own_instructions_and_a_longer_budget() {
        let story = Task::of("Tell me a bedtime story about a dragon");
        assert_eq!(story, Task::Story);
        assert_eq!(story.system(), STORY_PROMPT);
        assert!(STORY_PROMPT.contains(UNSURE_MARKER));
        assert_eq!(story.max_tokens(), STORY_MAX_TOKENS);
        assert_eq!(story.answer(UNSURE_MARKER), None);
        assert_eq!(
            story.answer(" Once upon a time. ").as_deref(),
            Some("Once upon a time.")
        );
        // The whole story fits the budget at the measured writing speed (5.8 tokens/s).
        assert!(f64::from(STORY_MAX_TOKENS) / 5.8 < STORY_TIME_BUDGET.as_secs_f64() - 30.0);
        assert!(f64::from(MAX_TOKENS) / 5.8 < TIME_BUDGET.as_secs_f64());
        let question = Task::of("Why is the sky blue?");
        assert_eq!(question, Task::Answer);
        assert_eq!(question.system(), SYSTEM_PROMPT);
        assert_eq!(question.max_tokens(), MAX_TOKENS);
        assert_eq!(question.answer("It is 3."), Some("It is 3.".into()));
    }

    #[test]
    fn a_math_answer_that_disagrees_with_the_exact_result_is_no_answer() {
        let math = Task::of("What is 37 times 48?");
        assert!(matches!(math, Task::Math(_)));
        assert_eq!(math.system(), SYSTEM_PROMPT);
        assert_eq!(math.max_tokens(), MAX_TOKENS);
        assert_eq!(math.answer("It is 1,776!").as_deref(), Some("It is 1,776!"));
        assert_eq!(math.answer("It is 1,767!"), None);
        assert_eq!(math.answer(UNSURE_MARKER), None);
    }
}
