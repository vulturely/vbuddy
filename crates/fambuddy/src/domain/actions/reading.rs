//! Reading a page held up to the FamBuddy's camera (docs/local-ai.md, "Reading with the
//! camera"): which spoken requests ask for it, how the text read from the photo is
//! cleaned and bounded, and how a request for help with it becomes a question. The photo
//! itself never reaches this module. No platform I/O here.
use super::{
    intent::{plain, MAX_REQUEST_BYTES},
    words::words,
};
use serde::{Deserialize, Serialize};

/// What a child wants done with the page they hold up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingTask {
    /// "Read this": the FamBuddy says the text itself, after a parent approves it.
    ReadOut,
    /// "Help me with this": the text and the request become a question for the usual
    /// routing.
    Help,
}

/// The longest text read from a page, in bytes: a few spoken sentences. Longer text is
/// cut at a word.
pub const MAX_READING_BYTES: usize = 600;

const READ_OUT: &[&[&str]] = &[
    &["read", "this"],
    &["read", "this", "page"],
    &["read", "this", "for", "me"],
    &["read", "this", "to", "me"],
    &["read", "this", "page", "for", "me"],
    &["read", "this", "page", "to", "me"],
    &["what", "does", "this", "say"],
    &["what", "does", "this", "page", "say"],
];
const HELP: &[&[&str]] = &[
    &["help", "me", "with", "this"],
    &["help", "me", "with", "this", "page"],
    &["help", "me", "solve", "this"],
    &["solve", "this"],
    &["what", "is", "the", "answer", "to", "this"],
];

/// What `request` asks to do with a page held up to the camera, or `None` when it is not
/// such a request. Matching is exact, after the usual politeness ("please", "can you",
/// ...), so "read this book about dragons" or "read me a story" are not.
pub fn task(request: &str) -> Option<ReadingTask> {
    if request.len() > MAX_REQUEST_BYTES {
        return None;
    }
    let all = words(request);
    let words = plain(&all);
    let is = |phrases: &[&[&str]]| {
        phrases.iter().any(|phrase| {
            words.len() == phrase.len() && words.iter().zip(phrase.iter()).all(|(a, b)| a == b)
        })
    };
    if is(READ_OUT) {
        Some(ReadingTask::ReadOut)
    } else if is(HELP) {
        Some(ReadingTask::Help)
    } else {
        None
    }
}

/// Symbols kept on their own: arithmetic and comparison read from a worksheet.
const SYMBOLS: &[char] = &[
    '+', '-', '=', '*', '/', '%', '<', '>', '×', '÷', '−', '(', ')', '?', '!', '.', ',',
];

/// Text recognized on a page as one line a voice can say: line breaks become spaces (a
/// word split by a hyphen at a line's end is joined again), characters other than
/// letters, digits, ordinary punctuation and arithmetic are dropped, tokens of stray
/// marks are removed, and the result is at most `MAX_READING_BYTES`, cut at a word.
/// Cleaning clean text changes nothing.
pub fn clean(raw: &str) -> String {
    let joined = raw
        .replace("-\r\n", "")
        .replace("-\n", "")
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201c}', '\u{201d}'], "\"");
    let kept: String = joined
        .chars()
        .map(|c| {
            if c.is_alphanumeric()
                || SYMBOLS.contains(&c)
                || matches!(c, '\'' | '"' | ':' | ';' | '&' | '$')
            {
                c
            } else {
                ' '
            }
        })
        .collect();
    let mut out = String::new();
    for token in kept.split_whitespace() {
        // A token of marks only is noise, unless it is one arithmetic symbol.
        let meaningful = token.chars().any(char::is_alphanumeric)
            || (token.chars().count() == 1
                && matches!(
                    token,
                    "+" | "-" | "=" | "*" | "/" | "×" | "÷" | "−" | "<" | ">"
                ));
        if !meaningful {
            continue;
        }
        let needed = token.len() + usize::from(!out.is_empty());
        if out.len() + needed > MAX_READING_BYTES {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(token);
    }
    out
}

/// True when cleaned text is worth saying: mostly letters and digits rather than marks,
/// and at least three of them, or a sum such as "2 + 2 =".
pub fn readable(text: &str) -> bool {
    let visible = text.chars().filter(|c| !c.is_whitespace()).count();
    let alphanumeric = text.chars().filter(|c| c.is_alphanumeric()).count();
    let digits = text.chars().filter(char::is_ascii_digit).count();
    let sum = digits >= 2 && text.contains(['+', '-', '=', '*', '/', '×', '÷', '−']);
    (alphanumeric >= 3 || sum) && alphanumeric * 2 >= visible
}

/// What separates the request from the page in a request for help.
const PAGE_MARKER: &str = "\n\nThe page says:\n";

/// The question for a request for help with a page: what was asked, then the text read
/// from it.
pub fn help_question(request: &str, page: &str) -> String {
    let request = request.trim();
    let mut first = request.chars();
    let request = match first.next() {
        Some(letter) => letter.to_uppercase().chain(first).collect::<String>(),
        None => String::new(),
    };
    format!("{request}.{PAGE_MARKER}{page}")
}

/// The page in a question made by `help_question`, if it is one.
pub fn page_of(question: &str) -> Option<&str> {
    question
        .split_once(PAGE_MARKER)
        .map(|(_, page)| page)
        .filter(|page| !page.is_empty())
}
