//! Checks the on-device AI's arithmetic. When a question is a calculation or a linear
//! equation the calculator reads with certainty, the last number the answer states must
//! be the exact result; anything the calculator cannot read is not checked.
use super::{
    calculator::{calculate, solve, Value},
    intent::{after, plain, CALCULATE, MAX_REQUEST_BYTES},
    rational::Rational,
    words::{digits, ends, number, words},
};

/// Openings and endings of an equation question ("solve 2x + 3 = 7", "if 2x = 8 what
/// is x").
const EQUATION_OPENINGS: &[&[&str]] = &[
    &["solve", "for", "x"],
    &["solve"],
    &["find", "x", "if"],
    &["find", "x", "when"],
    &["what", "is", "x", "if"],
    &["what", "is", "x", "when"],
    &["if"],
];
const EQUATION_ENDINGS: &[&[&str]] = &[&["for", "x"], &["what", "is", "x"], &["find", "x"]];

/// The exact number a question's answer must state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Expected(Rational);

impl Expected {
    /// The exact result of `question`, when it is a calculation or a linear equation in x
    /// with one solution; `None` for anything else, which is then not checked.
    pub fn of(question: &str) -> Option<Self> {
        if question.len() > MAX_REQUEST_BYTES {
            return None;
        }
        let all = words(question);
        let words = plain(&all);
        let calculation = after(words, CALCULATE).unwrap_or(words);
        if let Some(Ok(Value::Exact(value))) = calculate(calculation) {
            return Some(Self(value));
        }
        let mut equation = after(words, EQUATION_OPENINGS)?;
        if let Some(ending) = EQUATION_ENDINGS
            .iter()
            .find(|ending| equation.len() > ending.len() && ends(equation, ending))
        {
            equation = &equation[..equation.len() - ending.len()];
        }
        solve(equation).map(Self)
    }

    /// The exact result of text read from a page ("37 x 48 =", "2x + 3 = 7", "What is
    /// 12 + 5?"): a question `of` reads, a calculation that may end in "=", or a linear
    /// equation in x on its own; `None` for anything else, which is then not checked.
    pub fn of_page(page: &str) -> Option<Self> {
        if let Some(expected) = Self::of(page) {
            return Some(expected);
        }
        if page.len() > MAX_REQUEST_BYTES {
            return None;
        }
        let all = words(page);
        let words = all.strip_suffix(&["=".to_owned()]).unwrap_or(&all);
        if let Some(Ok(Value::Exact(value))) = calculate(words) {
            return Some(Self(value));
        }
        solve(words).map(Self)
    }

    /// The exact result as an answer: a whole number or a short decimal; `None` for a
    /// result that has no short exact decimal (such as 1/3).
    pub fn written(self) -> Option<String> {
        self.0.decimal(6)
    }

    /// True unless the answer's final number differs from the exact result. Numbers in
    /// digits count before numbers in words; a decimal may round the result to the
    /// places it shows. An answer that states no number is not contradicted.
    pub fn agrees(self, answer: &str) -> bool {
        let Some((stated, places)) = last_number(&words(answer)) else {
            return true;
        };
        if stated == self.0 {
            return true;
        }
        // A rounded decimal is right when it is within half a unit in its last place.
        places > 0
            && stated.checked_sub(self.0).is_ok_and(|difference| {
                let tolerance = Rational::new(1, 2 * 10_i128.pow(places.min(17))).ok();
                tolerance.is_some_and(|tolerance| difference.max(-difference) <= tolerance)
            })
    }
}

/// The last number in `words` with its decimal places, preferring numbers in digits.
/// A minus sign or "minus"/"negative" right before it counts when nothing it could
/// subtract from comes first.
fn last_number(words: &[String]) -> Option<(Rational, u32)> {
    let (mut in_digits, mut in_words) = (None, None);
    let mut index = 0;
    while index < words.len() {
        let Some((mut value, mut used, written)) = number(&words[index..]) else {
            index += 1;
            continue;
        };
        let mut places = 0;
        if written {
            places = words[index]
                .split_once('.')
                .map_or(0, |(_, fraction)| fraction.len() as u32);
            // "3/4" is a fraction.
            let fraction = (words.get(index + 1).map(String::as_str) == Some("/"))
                .then(|| words.get(index + 2).and_then(|word| digits(word)))
                .flatten()
                .filter(|denominator| value.is_integer() && denominator.is_integer());
            if let Some(denominator) = fraction.and_then(|d| value.checked_div(d).ok()) {
                value = denominator;
                used += 2;
                places = 0;
            }
        }
        let negative = index
            .checked_sub(1)
            .and_then(|before| words.get(before))
            .is_some_and(|sign| matches!(sign.as_str(), "-" | "minus" | "negative"))
            && index
                .checked_sub(2)
                .and_then(|before| words.get(before))
                .is_none_or(|word| {
                    word != "x" && word != ")" && number(std::slice::from_ref(word)).is_none()
                });
        if negative {
            value = -value;
        }
        let found = Some((value, places));
        if written {
            in_digits = found;
        } else {
            in_words = found;
        }
        index += used;
    }
    in_digits.or(in_words)
}
