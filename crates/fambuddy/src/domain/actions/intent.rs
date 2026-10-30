//! Which basic action a spoken request is, by exact English phrases (docs/local-ai.md,
//! "Basic actions"). Matching is deterministic and conservative: the whole request must
//! be one of the phrases, so anything else is an ordinary question.
use super::{
    calculator::{self, Failure, Value},
    words::{number, starts, words},
};
use std::time::Duration;

/// The longest request read for an action, in bytes. Longer ones are questions.
pub const MAX_REQUEST_BYTES: usize = 200;

/// A basic action the FamBuddy does itself, without any AI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Intent {
    Time,
    Date,
    /// Start a timer of this length (not yet checked against the timer limits).
    SetTimer(Duration),
    TimeLeft,
    /// Cancel timers: all of them, the one of this length, or the next one to finish.
    CancelTimer(Cancel),
    Louder,
    Quieter,
    /// Set the volume, 0 to 100.
    Volume(u8),
    StopListening,
    Calculate(Result<Value, Failure>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancel {
    All,
    Length(Duration),
    Next,
}

/// Politeness around a request that does not change it.
const LEADING: &[&[&str]] = &[
    &["please"],
    &["can", "you"],
    &["could", "you"],
    &["would", "you"],
    &["will", "you"],
];

const TIME: &[&[&str]] = &[
    &["what", "time", "is", "it"],
    &["what", "time", "is", "it", "now"],
    &["what", "time", "is", "it", "right", "now"],
    &["what", "is", "the", "time"],
    &["what", "is", "the", "time", "now"],
    &["tell", "me", "the", "time"],
    &["do", "you", "know", "what", "time", "it", "is"],
];
const DATE: &[&[&str]] = &[
    &["what", "is", "the", "date"],
    &["what", "is", "the", "date", "today"],
    &["what", "is", "todays", "date"],
    &["what", "date", "is", "it"],
    &["what", "date", "is", "it", "today"],
    &["what", "day", "is", "it"],
    &["what", "day", "is", "it", "today"],
    &["what", "day", "is", "today"],
    &["what", "is", "today"],
    &["what", "day", "of", "the", "week", "is", "it"],
    &["tell", "me", "the", "date"],
];
const TIME_LEFT: &[&[&str]] = &[
    &["how", "long", "is", "left"],
    &["how", "much", "time", "is", "left"],
    &["how", "long", "left"],
    &["how", "much", "longer"],
    &["how", "long", "is", "left", "on", "the", "timer"],
    &["how", "long", "is", "left", "on", "my", "timer"],
    &["how", "much", "time", "is", "left", "on", "the", "timer"],
    &["how", "much", "time", "is", "left", "on", "my", "timer"],
    &["how", "much", "time", "is", "left", "on", "the", "timers"],
    &["how", "much", "time", "is", "left", "on", "my", "timers"],
];
const LOUDER: &[&[&str]] = &[
    &["louder"],
    &["a", "bit", "louder"],
    &["volume", "up"],
    &["turn", "it", "up"],
    &["turn", "up", "the", "volume"],
    &["turn", "the", "volume", "up"],
    &["speak", "louder"],
    &["talk", "louder"],
    &["be", "louder"],
];
const QUIETER: &[&[&str]] = &[
    &["quieter"],
    &["softer"],
    &["a", "bit", "quieter"],
    &["volume", "down"],
    &["turn", "it", "down"],
    &["turn", "down", "the", "volume"],
    &["turn", "the", "volume", "down"],
    &["speak", "quieter"],
    &["speak", "softer"],
    &["talk", "quieter"],
    &["talk", "softer"],
    &["be", "quieter"],
];
const STOP_LISTENING: &[&[&str]] = &[
    &["stop", "listening"],
    &["stop", "listening", "to", "me"],
    &["mute"],
    &["mute", "yourself"],
];
/// What comes before a volume level: "volume 50", "set the volume to fifty".
const VOLUME: &[&[&str]] = &[
    &["volume"],
    &["volume", "to"],
    &["set", "volume", "to"],
    &["set", "the", "volume", "to"],
    &["change", "the", "volume", "to"],
    &["turn", "the", "volume", "to"],
];
/// What comes before a timer's length: "set a timer for ten minutes".
const TIMER_FOR: &[&[&str]] = &[
    &["set", "a", "timer", "for"],
    &["set", "timer", "for"],
    &["set", "the", "timer", "for"],
    &["start", "a", "timer", "for"],
    &["start", "timer", "for"],
    &["timer", "for"],
];
/// Around a timer's length: "set a ten minute timer".
const TIMER_AROUND: &[&[&str]] = &[&["set", "a"], &["start", "a"]];
const CANCEL: &[&str] = &["cancel", "stop", "delete", "clear"];
/// What may come before a calculation: "what is 37 times 48".
pub(super) const CALCULATE: &[&[&str]] = &[
    &["what", "is"],
    &["how", "much", "is"],
    &["calculate"],
    &["compute"],
    &["work", "out"],
];

/// `words` without politeness at either end.
pub(super) fn plain(mut words: &[String]) -> &[String] {
    while let Some(phrase) = LEADING.iter().find(|phrase| starts(words, phrase)) {
        words = &words[phrase.len()..];
    }
    while let Some((last, rest)) = words.split_last() {
        if last != "please" {
            break;
        }
        words = rest;
    }
    words
}
fn is(words: &[String], phrases: &[&[&str]]) -> bool {
    phrases
        .iter()
        .any(|phrase| words.len() == phrase.len() && starts(words, phrase))
}
/// `words` after one of `prefixes`, if they start with one.
pub(super) fn after<'a>(words: &'a [String], prefixes: &[&[&str]]) -> Option<&'a [String]> {
    prefixes
        .iter()
        .filter(|prefix| starts(words, prefix))
        .map(|prefix| &words[prefix.len()..])
        .min_by_key(|rest| rest.len())
}

fn unit(word: &str) -> Option<u64> {
    Some(match word {
        "second" | "seconds" | "sec" | "secs" => 1,
        "minute" | "minutes" | "min" | "mins" => 60,
        "hour" | "hours" | "hr" | "hrs" => 3_600,
        _ => return None,
    })
}

/// A length of time that is all of `words`: "ten minutes", "1 hour and 30 minutes",
/// "two and a half minutes", "a minute and a half", "half an hour". Whole seconds only.
pub fn duration(words: &[String]) -> Option<Duration> {
    if let [half, a, unit_word] = words {
        if half == "half" && matches!(a.as_str(), "a" | "an") {
            let seconds = unit(unit_word)?;
            return (seconds % 2 == 0).then(|| Duration::from_secs(seconds / 2));
        }
    }
    let (mut rest, mut halves) = (words, 0_u128);
    loop {
        let (amount, used) = match rest.first().map(String::as_str) {
            Some("a" | "an") if rest.get(1).is_some_and(|word| unit(word).is_some()) => {
                (super::rational::Rational::integer(1).ok()?, 1)
            }
            _ => {
                let (value, used, _) = number(rest)?;
                (value, used)
            }
        };
        let seconds = u128::from(unit(rest.get(used)?)?);
        rest = &rest[used + 1..];
        // Half-seconds, so "a minute and a half" stays whole.
        let numerator = u128::try_from(amount.numerator()).ok()?;
        let denominator = u128::try_from(amount.denominator()).ok()?;
        let scaled = numerator.checked_mul(seconds * 2)?;
        if scaled % denominator != 0 {
            return None;
        }
        halves = halves.checked_add(scaled / denominator)?;
        if starts(rest, &["and", "a", "half"]) {
            halves = halves.checked_add(seconds)?;
            rest = &rest[3..];
        }
        match rest {
            [] => break,
            [and, more @ ..] if and == "and" && !more.is_empty() => rest = more,
            // "1 hour 30 minutes": the next amount follows at once.
            _ => (),
        }
    }
    if halves == 0 || halves % 2 != 0 {
        return None;
    }
    Some(Duration::from_secs(u64::try_from(halves / 2).ok()?))
}

fn timer(words: &[String]) -> Option<Intent> {
    if let Some(length) = after(words, TIMER_FOR).and_then(duration) {
        return Some(Intent::SetTimer(length));
    }
    let middle = after(words, TIMER_AROUND)?.strip_suffix(&["timer".to_owned()])?;
    duration(middle).map(Intent::SetTimer)
}

fn cancel(words: &[String]) -> Option<Intent> {
    let (verb, rest) = words.split_first()?;
    if !CANCEL.contains(&verb.as_str()) {
        return None;
    }
    let (all, rest) = match after(rest, &[&["all", "the"], &["all", "my"], &["all"]]) {
        Some(rest) => (true, rest),
        None => (false, after(rest, &[&["the"], &["my"]]).unwrap_or(rest)),
    };
    match rest {
        [timers] if timers == "timers" => Some(Intent::CancelTimer(Cancel::All)),
        [timer] if timer == "timer" && !all => Some(Intent::CancelTimer(Cancel::Next)),
        [length @ .., timer] if timer == "timer" && !all => {
            duration(length).map(|length| Intent::CancelTimer(Cancel::Length(length)))
        }
        _ => None,
    }
}

fn volume(words: &[String]) -> Option<Intent> {
    let rest = after(words, VOLUME)?;
    let (value, used, _) = number(rest)?;
    let rest = &rest[used..];
    if !(rest.is_empty() || is(rest, &[&["percent"], &["%"]])) || !value.is_integer() {
        return None;
    }
    u8::try_from(value.numerator())
        .ok()
        .filter(|level| *level <= 100)
        .map(Intent::Volume)
}

fn calculation(words: &[String]) -> Option<Intent> {
    let question = after(words, CALCULATE).unwrap_or(words);
    calculator::calculate(question).map(Intent::Calculate)
}

/// The basic action `request` asks for, or `None` for an ordinary question.
pub fn intent(request: &str) -> Option<Intent> {
    if request.len() > MAX_REQUEST_BYTES {
        return None;
    }
    let all = words(request);
    let words = plain(&all);
    if words.is_empty() {
        return None;
    }
    if is(words, TIME) {
        return Some(Intent::Time);
    }
    if is(words, DATE) {
        return Some(Intent::Date);
    }
    if is(words, TIME_LEFT) {
        return Some(Intent::TimeLeft);
    }
    if is(words, LOUDER) {
        return Some(Intent::Louder);
    }
    if is(words, QUIETER) {
        return Some(Intent::Quieter);
    }
    if is(words, STOP_LISTENING) {
        return Some(Intent::StopListening);
    }
    timer(words)
        .or_else(|| cancel(words))
        .or_else(|| volume(words))
        .or_else(|| calculation(words))
}

/// Openings of a story request: "tell me a bedtime story about a dragon".
const STORY_OPENINGS: &[&[&str]] = &[
    &["tell", "me", "a"],
    &["tell", "us", "a"],
    &["read", "me", "a"],
    &["make", "up", "a"],
    &["i", "want", "a"],
];
/// Words that may describe the story asked for.
const STORY_KINDS: &[&str] = &[
    "bedtime", "short", "little", "funny", "silly", "new", "nice",
];
/// What may follow "story" in a story request.
const STORY_SUBJECTS: &[&str] = &["about", "with", "where", "of", "for"];

/// True when `request` asks for a story: an opening, at most two describing words,
/// "story", then nothing or what it should be about.
pub fn is_story(request: &str) -> bool {
    let all = words(request);
    let Some(rest) = after(plain(&all), STORY_OPENINGS) else {
        return false;
    };
    let kinds = rest
        .iter()
        .take_while(|word| STORY_KINDS.contains(&word.as_str()))
        .count();
    match &rest[kinds..] {
        [story] => kinds <= 2 && story == "story",
        [story, subject, _, ..] => {
            kinds <= 2 && story == "story" && STORY_SUBJECTS.contains(&subject.as_str())
        }
        _ => false,
    }
}
