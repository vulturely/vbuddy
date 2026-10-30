//! Spoken and typed English as plain lowercase words, and the numbers in them. Speech
//! recognition writes numbers as words ("thirty seven"); typed text uses digits.
use super::rational::Rational;

/// Words and symbols: lowercase, contractions expanded, punctuation removed, and the
/// arithmetic symbols `+ - * / ^ ( ) % =` as words of their own.
pub fn words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{2212}' | '\u{2013}' => '-',
            '\u{00d7}' => '*',
            '\u{00f7}' => '/',
            c => c,
        })
        .collect();
    let mut out = String::with_capacity(chars.len() + 8);
    for (index, &c) in chars.iter().enumerate() {
        let before = index.checked_sub(1).map(|i| chars[i]);
        let after = chars.get(index + 1).copied();
        let between = |test: fn(char) -> bool| before.is_some_and(test) && after.is_some_and(test);
        match c {
            '+' | '*' | '/' | '^' | '(' | ')' | '%' | '=' => {
                out.push(' ');
                out.push(c);
                out.push(' ');
            }
            // "thirty-seven" is one number; anything else is a minus sign.
            '-' if between(char::is_alphabetic) => out.push(' '),
            '-' => out.push_str(" - "),
            // "1,776" and "3.5" keep their separators; other commas and stops end a word.
            ',' if between(|c| c.is_ascii_digit()) => (),
            '.' if between(|c| c.is_ascii_digit()) => out.push('.'),
            '\'' => out.push('\''),
            c if c.is_alphanumeric() => {
                // "2x" is two words; so is "10th".
                if before.is_some_and(|b| {
                    b.is_alphanumeric() && b.is_ascii_digit() != c.is_ascii_digit()
                }) {
                    out.push(' ');
                }
                out.push(c);
            }
            _ => out.push(' '),
        }
    }
    let mut words = Vec::new();
    for word in out.split_whitespace() {
        let word = word.trim_matches('\'');
        match word.strip_suffix("'s") {
            Some(stem @ ("what" | "it" | "that" | "how" | "there" | "who" | "where")) => {
                words.push(stem.to_owned());
                words.push("is".to_owned());
            }
            _ => match word.replace('\'', "").as_str() {
                "" => (),
                "whats" => words.extend(["what".to_owned(), "is".to_owned()]),
                word => words.push(word.to_owned()),
            },
        }
    }
    words
}

/// True when `words` starts with `prefix`.
pub fn starts(words: &[String], prefix: &[&str]) -> bool {
    words.len() >= prefix.len() && words.iter().zip(prefix).all(|(word, part)| word == part)
}

/// True when `words` ends with `suffix`.
pub fn ends(words: &[String], suffix: &[&str]) -> bool {
    words.len() >= suffix.len()
        && words[words.len() - suffix.len()..]
            .iter()
            .zip(suffix)
            .all(|(word, part)| word == part)
}

/// A number written in digits ("1776", "3.5") as a whole word.
pub fn digits(word: &str) -> Option<Rational> {
    word.bytes()
        .next()
        .filter(u8::is_ascii_digit)
        .and_then(|_| Rational::parse_decimal(word))
}

fn unit(word: &str) -> Option<i128> {
    Some(match word {
        "zero" => 0,
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        _ => return None,
    })
}
fn teen(word: &str) -> Option<i128> {
    Some(match word {
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        "thirteen" => 13,
        "fourteen" => 14,
        "fifteen" => 15,
        "sixteen" => 16,
        "seventeen" => 17,
        "eighteen" => 18,
        "nineteen" => 19,
        _ => return None,
    })
}
fn tens(word: &str) -> Option<i128> {
    Some(match word {
        "twenty" => 20,
        "thirty" => 30,
        "forty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "seventy" => 70,
        "eighty" => 80,
        "ninety" => 90,
        _ => return None,
    })
}
fn scale(word: &str) -> Option<i128> {
    Some(match word {
        "thousand" => 1_000,
        "million" => 1_000_000,
        "billion" => 1_000_000_000,
        _ => return None,
    })
}
/// "half", "thirds", "quarter" ... "tenths": the denominator a spoken fraction names.
fn denominator(word: &str) -> Option<i128> {
    Some(match word.strip_suffix('s').unwrap_or(word) {
        "half" | "halve" => 2,
        "third" => 3,
        "quarter" | "fourth" => 4,
        "fifth" => 5,
        "sixth" => 6,
        "seventh" => 7,
        "eighth" => 8,
        "ninth" => 9,
        "tenth" => 10,
        _ => return None,
    })
}

/// What the last word of a whole number was, so that only well-formed numbers are read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Start,
    Unit,
    Teen,
    Tens,
    Hundred,
    Scale,
}

/// A whole number in words from the start of `words`: "seven", "thirty seven", "one
/// hundred and five", "two thousand twenty six", "a hundred". Returns it and how many
/// words it used.
fn whole(words: &[String]) -> Option<(i128, usize)> {
    let (mut total, mut current, mut last, mut used) = (0_i128, 0_i128, Last::Start, 0);
    let mut largest_scale = i128::MAX;
    let mut index = 0;
    while let Some(word) = words.get(index) {
        let word = word.as_str();
        let next = words.get(index + 1).map(String::as_str);
        let step = if let Some(value) = unit(word) {
            if !matches!(last, Last::Start | Last::Tens | Last::Hundred | Last::Scale)
                || (last == Last::Tens && value == 0)
            {
                break;
            }
            current += value;
            Last::Unit
        } else if let Some(value) = teen(word) {
            if !matches!(last, Last::Start | Last::Hundred | Last::Scale) {
                break;
            }
            current += value;
            Last::Teen
        } else if let Some(value) = tens(word) {
            if !matches!(last, Last::Start | Last::Hundred | Last::Scale) {
                break;
            }
            current += value;
            Last::Tens
        } else if word == "hundred" {
            if !matches!(last, Last::Unit | Last::Teen | Last::Tens) || current == 0 {
                break;
            }
            current *= 100;
            Last::Hundred
        } else if let Some(value) = scale(word) {
            if !matches!(last, Last::Unit | Last::Teen | Last::Tens | Last::Hundred)
                || current == 0
                || value >= largest_scale
            {
                break;
            }
            largest_scale = value;
            total += current * value;
            current = 0;
            Last::Scale
        } else if matches!(word, "a" | "an")
            && last == Last::Start
            && next.is_some_and(|next| next == "hundred" || scale(next).is_some())
        {
            current = 1;
            Last::Unit
        } else if word == "and"
            && matches!(last, Last::Hundred | Last::Scale)
            && next.is_some_and(|next| {
                unit(next).is_some() || teen(next).is_some() || tens(next).is_some()
            })
        {
            index += 1;
            continue;
        } else {
            break;
        };
        last = step;
        index += 1;
        used = index;
    }
    (used > 0).then_some((total + current, used))
}

/// A number from the start of `words`, in digits or words, with spoken decimals ("three
/// point one four") and fractions ("three quarters", "a half", "two and a half").
/// Returns the value, how many words it used, and whether it was written in digits.
pub fn number(words: &[String]) -> Option<(Rational, usize, bool)> {
    let first = words.first()?;
    if let Some(value) = digits(first) {
        return Some((value, 1, true));
    }
    // "a half", "a quarter", "a third".
    if matches!(first.as_str(), "a" | "an" | "one") {
        if let Some(denominator) = words.get(1).and_then(|word| denominator(word)) {
            return Some((Rational::new(1, denominator).ok()?, 2, false));
        }
    }
    let (value, mut used) = whole(words)?;
    let mut value = Rational::integer(value).ok()?;
    let rest = &words[used..];
    if rest.first().is_some_and(|word| word == "point") {
        let decimals: Vec<i128> = rest[1..]
            .iter()
            .map_while(|word| unit(word))
            .take(7)
            .collect();
        if decimals.is_empty() || decimals.len() > 6 {
            return None;
        }
        let fraction = decimals.iter().fold(0, |sum, digit| sum * 10 + digit);
        value = value
            .checked_add(Rational::new(fraction, 10_i128.pow(decimals.len() as u32)).ok()?)
            .ok()?;
        used += 1 + decimals.len();
    } else if let Some(denominator) = rest.first().and_then(|word| denominator(word)) {
        value = value
            .checked_div(Rational::integer(denominator).ok()?)
            .ok()?;
        used += 1;
    } else if starts(rest, &["and", "a", "half"]) {
        value = value.checked_add(Rational::new(1, 2).ok()?).ok()?;
        used += 3;
    } else if starts(rest, &["and", "a", "quarter"]) {
        value = value.checked_add(Rational::new(1, 4).ok()?).ok()?;
        used += 3;
    }
    Some((value, used, false))
}
