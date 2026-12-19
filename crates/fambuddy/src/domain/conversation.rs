//! A conversation's earlier exchanges, sent to an AI with the next question so it can
//! follow up ("and why is that?"). A conversation is one device and one known speaker:
//! a child's history never reaches another child's or a parent's question. Only questions
//! a parent approved whose answer was approved and handed to the device to speak are
//! kept; rejected, cancelled and unanswered turns never are. Fixed replies and parent
//! announcements are not exchanges.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The most exchanges sent with one question.
pub const MAX_EXCHANGES: usize = 10;
/// The most characters of earlier questions and answers sent with one question.
pub const MAX_CHARS: usize = 4_000;
/// How long an exchange belongs to the conversation; older ones are deleted.
pub const WINDOW_MINUTES: i64 = 30;

/// One approved question and the approved answer the device spoke.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exchange {
    pub question: String,
    pub answer: String,
}

/// Whose conversation a turn belongs to; `None` for a voice the device could not tell
/// apart, which never has history.
pub fn speaker(speaker: Uuid) -> Option<Uuid> {
    (!speaker.is_nil()).then_some(speaker)
}

/// The newest exchanges that fit the limits, given newest first and returned oldest
/// first, as an AI reads a conversation. An exchange that does not fit ends the history:
/// nothing older than a dropped exchange is sent.
pub fn bounded(newest_first: impl IntoIterator<Item = Exchange>) -> Vec<Exchange> {
    let mut kept = Vec::new();
    let mut used = 0;
    for exchange in newest_first.into_iter().take(MAX_EXCHANGES) {
        let size = exchange.question.chars().count() + exchange.answer.chars().count();
        if used + size > MAX_CHARS {
            break;
        }
        used += size;
        kept.push(exchange);
    }
    kept.reverse();
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exchange(n: usize, size: usize) -> Exchange {
        Exchange {
            question: format!("q{n}"),
            answer: "a".repeat(size),
        }
    }

    #[test]
    fn history_is_oldest_first_and_capped_by_count() {
        let newest_first = (0..15).map(|n| exchange(n, 1));
        let kept = bounded(newest_first);
        assert_eq!(kept.len(), MAX_EXCHANGES);
        assert_eq!(kept.first().unwrap().question, "q9");
        assert_eq!(kept.last().unwrap().question, "q0");
    }

    #[test]
    fn history_stops_at_the_character_budget_without_skipping() {
        let kept = bounded([exchange(0, 3_000), exchange(1, 2_000), exchange(2, 10)]);
        assert_eq!(kept, vec![exchange(0, 3_000)]);
        assert!(bounded([exchange(0, MAX_CHARS)]).is_empty());
    }

    #[test]
    fn an_unknown_voice_has_no_conversation() {
        assert_eq!(speaker(Uuid::nil()), None);
        let known = Uuid::new_v4();
        assert_eq!(speaker(known), Some(known));
    }
}
