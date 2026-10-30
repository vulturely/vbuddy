use super::{
    calculation_reply, calculator, intent, is_story, words, Cancel, Expected, Failure, Intent,
    Rational, Value,
};
use std::time::Duration;

fn exact(numerator: i128, denominator: i128) -> Value {
    Value::Exact(Rational::new(numerator, denominator).unwrap())
}
fn calculation(request: &str) -> Option<Result<Value, Failure>> {
    match intent(request) {
        Some(Intent::Calculate(result)) => Some(result),
        _ => None,
    }
}
fn reply(request: &str) -> String {
    calculation_reply(calculation(request).unwrap_or_else(|| panic!("{request}")))
}
fn minutes(count: u64) -> Duration {
    Duration::from_secs(count * 60)
}

#[test]
fn words_are_lowercase_with_symbols_split_and_contractions_expanded() {
    assert_eq!(
        words::words("What's 1,776 ÷ (3.5+x)? It’s thirty-seven, 2x-1."),
        [
            "what", "is", "1776", "/", "(", "3.5", "+", "x", ")", "it", "is", "thirty", "seven",
            "2", "x", "-", "1"
        ]
    );
    assert_eq!(
        words::words("Today's whats −5 × 2"),
        ["todays", "what", "is", "-", "5", "*", "2"]
    );
    assert!(words::words(" ' !? ").is_empty());
}

#[test]
fn spoken_numbers_are_read_exactly() {
    let read = |text: &str| {
        let all = words::words(text);
        words::number(&all)
    };
    let whole = |text: &str| read(text).map(|(value, used, _)| (value.numerator(), used));
    assert_eq!(whole("seven"), Some((7, 1)));
    assert_eq!(whole("thirty seven times"), Some((37, 2)));
    assert_eq!(whole("one hundred and five"), Some((105, 4)));
    assert_eq!(whole("two thousand twenty six"), Some((2026, 4)));
    assert_eq!(whole("a hundred"), Some((100, 2)));
    assert_eq!(whole("fifteen hundred"), Some((1500, 2)));
    assert_eq!(whole("two hundred thousand"), Some((200_000, 3)));
    assert_eq!(
        whole("one million two hundred thousand"),
        Some((1_200_000, 5))
    );
    assert_eq!(whole("nine billion"), Some((9_000_000_000, 2)));
    // Malformed runs stop where they stop being a number.
    assert_eq!(whole("twenty thirty"), Some((20, 1)));
    assert_eq!(whole("five six"), Some((5, 1)));
    assert_eq!(whole("twenty zero"), Some((20, 1)));
    assert_eq!(whole("eleven twelve"), Some((11, 1)));
    assert_eq!(whole("thousand"), None);
    assert_eq!(whole("one thousand thousand"), Some((1000, 2)));
    assert_eq!(whole("one hundred and"), Some((100, 2)));
    assert_eq!(whole("a dog"), None);
    assert_eq!(whole("zero hundred"), Some((0, 1)));
    let value = |text: &str| read(text).map(|(value, _, _)| value);
    assert_eq!(
        value("three point one four"),
        Some(Rational::new(314, 100).unwrap())
    );
    assert_eq!(value("three point"), None);
    assert_eq!(value("one point one two three four five six seven"), None);
    assert_eq!(value("three quarters"), Some(Rational::new(3, 4).unwrap()));
    assert_eq!(value("a half"), Some(Rational::new(1, 2).unwrap()));
    assert_eq!(value("one third"), Some(Rational::new(1, 3).unwrap()));
    assert_eq!(value("two and a half"), Some(Rational::new(5, 2).unwrap()));
    assert_eq!(
        value("two and a quarter"),
        Some(Rational::new(9, 4).unwrap())
    );
    assert_eq!(value("five eighths"), Some(Rational::new(5, 8).unwrap()));
    assert_eq!(value("two seconds"), Some(Rational::integer(2).unwrap()));
    assert_eq!(read("12.5"), Some((Rational::new(25, 2).unwrap(), 1, true)));
    assert_eq!(read("1234567890123456789"), None);
}

#[test]
fn time_date_and_timer_phrases_match_exactly() {
    for request in [
        "what time is it",
        "What time is it?",
        "what's the time",
        "please tell me the time",
        "could you tell me the time please",
        "what time is it right now",
    ] {
        assert_eq!(intent(request), Some(Intent::Time), "{request}");
    }
    for request in [
        "what's the date",
        "what day is it",
        "what day is it today",
        "what is today's date",
        "can you tell me the date",
    ] {
        assert_eq!(intent(request), Some(Intent::Date), "{request}");
    }
    let timers = [
        ("set a timer for 10 minutes", minutes(10)),
        ("set a timer for ten minutes", minutes(10)),
        (
            "please start a timer for thirty seconds",
            Duration::from_secs(30),
        ),
        ("set a ten minute timer", minutes(10)),
        ("start a 5 minute timer", minutes(5)),
        ("timer for one hour and thirty minutes", minutes(90)),
        ("set a timer for 1 hour 30 minutes", minutes(90)),
        (
            "set a timer for two and a half minutes",
            Duration::from_secs(150),
        ),
        (
            "set a timer for a minute and a half",
            Duration::from_secs(90),
        ),
        ("set a timer for half an hour", minutes(30)),
        ("set a timer for an hour", minutes(60)),
        ("set a timer for twenty five hours", minutes(25 * 60)),
    ];
    for (request, length) in timers {
        assert_eq!(intent(request), Some(Intent::SetTimer(length)), "{request}");
    }
    for request in [
        "how long is left",
        "how much time is left on my timer",
        "how much longer",
    ] {
        assert_eq!(intent(request), Some(Intent::TimeLeft), "{request}");
    }
    let cancels = [
        ("cancel the timer", Cancel::Next),
        ("stop the timer", Cancel::Next),
        ("cancel timer", Cancel::Next),
        ("cancel all timers", Cancel::All),
        ("cancel all the timers", Cancel::All),
        ("cancel the timers", Cancel::All),
        ("delete my ten minute timer", Cancel::Length(minutes(10))),
    ];
    for (request, which) in cancels {
        assert_eq!(
            intent(request),
            Some(Intent::CancelTimer(which)),
            "{request}"
        );
    }
}

#[test]
fn volume_and_listening_phrases_match_exactly() {
    for request in [
        "louder",
        "turn it up",
        "volume up please",
        "can you speak louder",
    ] {
        assert_eq!(intent(request), Some(Intent::Louder), "{request}");
    }
    for request in ["quieter", "softer", "turn the volume down", "talk quieter"] {
        assert_eq!(intent(request), Some(Intent::Quieter), "{request}");
    }
    for (request, level) in [
        ("volume 50", 50),
        ("volume fifty", 50),
        ("set the volume to 0", 0),
        ("set volume to one hundred", 100),
        ("volume to seventy percent", 70),
        ("volume 30 %", 30),
    ] {
        assert_eq!(intent(request), Some(Intent::Volume(level)), "{request}");
    }
    for request in ["stop listening", "mute", "please stop listening to me"] {
        assert_eq!(intent(request), Some(Intent::StopListening), "{request}");
    }
}

#[test]
fn near_misses_are_ordinary_questions() {
    for request in [
        "",
        "please",
        "what time is it in london",
        "what is a timer",
        "set a timer",
        "set a timer for later",
        "set a timer for 1.5 seconds",
        "set a timer for zero minutes",
        "set a timer for half a second",
        "set a timer for ten minutes and",
        "set a timer for ten",
        "set an alarm for seven",
        "set a ten minute",
        "how long is a minute",
        "cancel my homework",
        "cancel all the timer",
        "cancel the blue timer",
        "stop",
        "volume",
        "volume two hundred",
        "volume 12.5",
        "volume fifty please now",
        "turn it up to eleven",
        "stop listening to music",
        "unmute",
        "start listening",
        "what is it",
        "what is five",
        "what is 5 dogs plus 3 dogs",
        "what is two and two",
        "what is the meaning of life",
        "is it 5 times 3",
        "what is x times 2",
        "what is 2 +",
        "what is (2 + 3",
        "what is 2 + 3)",
        "of 5",
        "why is the sky blue",
        "tell me a story",
    ] {
        assert_eq!(intent(request), None, "{request}");
    }
    let long = format!("what is {}", "one plus ".repeat(30));
    assert_eq!(intent(&long), None);
}

#[test]
fn the_calculator_is_exact() {
    let cases = [
        ("what is 37 times 48", exact(1776, 1)),
        ("what is thirty seven times forty eight", exact(1776, 1)),
        ("what's 15 percent of 80", exact(12, 1)),
        ("fifteen percent of eighty", exact(12, 1)),
        ("50%", exact(1, 2)),
        ("what is the square root of 144", exact(12, 1)),
        ("square root of nine quarters", exact(3, 2)),
        ("what is 3/4 + 0.5", exact(5, 4)),
        ("what is three quarters plus a half", exact(5, 4)),
        ("(2 + 3) * 4", exact(20, 1)),
        ("2 + 3 * 4", exact(14, 1)),
        ("10 - 2 - 3", exact(5, 1)),
        ("48 / 4 / 2", exact(6, 1)),
        ("2 ^ 3 ^ 2", exact(512, 1)),
        ("-2 ^ 2", exact(-4, 1)),
        ("2 to the power of ten", exact(1024, 1)),
        ("two raised to the power of minus one", exact(1, 2)),
        ("five squared", exact(25, 1)),
        ("three cubed", exact(27, 1)),
        ("minus five plus three", exact(-2, 1)),
        ("negative 7 times + 2", exact(-14, 1)),
        ("calculate 1,776 divided by 48", exact(37, 1)),
        ("how much is 1 over 3 plus 1 over 6", exact(1, 2)),
        ("work out 7 multiplied by 6", exact(42, 1)),
        ("compute 10 take away 4", exact(6, 1)),
        ("6 x 7", exact(42, 1)),
        ("6 × 7", exact(42, 1)),
        ("0.1 + 0.2", exact(3, 10)),
        ("one point five times two", exact(3, 1)),
        ("1 to the power of 1000000", exact(1, 1)),
        ("minus 1 to the power of 1001", exact(-1, 1)),
        ("0 ^ 5", exact(0, 1)),
        ("0 ^ 0", exact(1, 1)),
        ("2 ^ 0", exact(1, 1)),
        ("10 per cent of 30", exact(3, 1)),
        ("sqrt 0.25", exact(1, 2)),
    ];
    for (request, value) in cases {
        assert_eq!(calculation(request), Some(Ok(value)), "{request}");
    }
    let Some(Ok(Value::Approx(root))) = calculation("square root of 2") else {
        panic!("an approximate root");
    };
    assert!((root - std::f64::consts::SQRT_2).abs() < 1e-12);
    assert_eq!(reply("what is 37 times 48"), "The answer is 1776.");
    assert_eq!(reply("what is 1 divided by 8"), "The answer is 0.125.");
    assert_eq!(
        reply("what is 10 divided by 3"),
        "The answer is about 3.333."
    );
    assert_eq!(reply("what is -10 divided by 4"), "The answer is -2.5.");
    assert_eq!(reply("square root of 2"), "The answer is about 1.414.");
    assert_eq!(
        reply("square root of 2 times square root of 2"),
        "The answer is about 2."
    );
    assert_eq!(
        reply("square root of 2 minus square root of 2"),
        "The answer is about 0."
    );
    assert_eq!(reply("square root of 2 squared"), "The answer is 2.");
    assert_eq!(
        reply("(square root of 2) to the power of -2"),
        "The answer is about 0.5."
    );
    assert_eq!(
        reply("square root of 2 plus 1 divided by 2"),
        "The answer is about 1.914."
    );
    assert_eq!(
        reply("square root of square root of 16"),
        "The answer is 2."
    );
    assert_eq!(
        reply("square root of square root of 2"),
        "The answer is about 1.189."
    );
    assert_eq!(reply("- square root of 2"), "The answer is about -1.414.");
    assert_eq!(
        reply("(square root of 2) percent"),
        "The answer is about 0.014."
    );
}

#[test]
fn the_calculator_refuses_safely() {
    let failures = [
        ("what is 10 divided by 0", Failure::DivisionByZero),
        ("what is 5 over (2 - 2)", Failure::DivisionByZero),
        ("what is 0 to the power of -1", Failure::DivisionByZero),
        ("square root of 2 divided by 0", Failure::DivisionByZero),
        ("2 to the power of 64", Failure::TooBig),
        ("2 to the power of 1000000", Failure::TooBig),
        ("10 to the power of 18 times 10", Failure::TooBig),
        (
            "one billion times one billion times one billion",
            Failure::TooBig,
        ),
        ("(square root of 2) to the power of 200", Failure::TooBig),
        ("(square root of 2) to the power of 65", Failure::TooBig),
        (
            "square root of 2 times 10 to the power of 18 times 10",
            Failure::TooBig,
        ),
        ("square root of -4", Failure::NegativeRoot),
        (
            "square root of (0 - square root of 2)",
            Failure::NegativeRoot,
        ),
        ("2 to the power of a half", Failure::FractionalPower),
        ("2 ^ square root of 2", Failure::FractionalPower),
    ];
    for (request, failure) in failures {
        assert_eq!(calculation(request), Some(Err(failure)), "{request}");
    }
    assert_eq!(
        reply("what is 10 divided by 0"),
        "You can't divide by zero, so that one has no answer."
    );
    assert_eq!(
        reply("2 ^ 99"),
        "That number is too big for me to work out."
    );
    assert_eq!(
        reply("square root of minus nine"),
        "I can't find the square root of a negative number."
    );
    assert_eq!(
        reply("4 to the power of 0.5"),
        "I can only work out powers that are whole numbers."
    );
    // Bounded input: too many symbols, or too long a request, is not a calculation.
    let symbols = format!("1{}", " + 1".repeat(calculator::MAX_TOKENS));
    assert_eq!(calculator::calculate(&words::words(&symbols)), None);
    let nested = format!("{}1{}", "(".repeat(30), ")".repeat(30));
    assert_eq!(calculator::calculate(&words::words(&nested)), None);
    assert_eq!(intent(&format!("{} + 1", "9".repeat(200))), None);
}

#[test]
fn rationals_stay_reduced_and_bounded() {
    let half = Rational::new(2, -4).unwrap();
    assert_eq!((half.numerator(), half.denominator()), (-1, 2));
    assert_eq!(Rational::new(1, 0), Err(Failure::DivisionByZero));
    assert_eq!(
        Rational::integer(rational_limit() + 1),
        Err(Failure::TooBig)
    );
    assert_eq!(Rational::new(1, rational_limit() + 1), Err(Failure::TooBig));
    assert!(Rational::new(1, 3).unwrap() < Rational::new(1, 2).unwrap());
    assert_eq!(
        Rational::new(-3, 8).unwrap().decimal(6).as_deref(),
        Some("-0.375")
    );
    assert_eq!(Rational::new(1, 3).unwrap().decimal(6), None);
    assert_eq!(Rational::new(1, 128).unwrap().decimal(6), None);
    assert_eq!(
        Rational::new(1, 64).unwrap().decimal(6).as_deref(),
        Some("0.015625")
    );
    assert_eq!(Rational::new(8, 9).unwrap().sqrt(), None);
    assert_eq!(Rational::new(-4, 1).unwrap().sqrt(), None);
    assert_eq!(Rational::parse_decimal("-0.50"), Rational::new(-1, 2).ok());
    for invalid in ["", "-", "1.", ".5", "1.2.3", "1e5", "12345678901234567890"] {
        assert_eq!(Rational::parse_decimal(invalid), None, "{invalid}");
    }
    assert_eq!(Rational::new(1, 2).unwrap().pow(-2), Rational::integer(4));
    assert_eq!(Rational::new(-1, 2).unwrap().pow(3), Rational::new(-1, 8));
    assert_eq!(
        Rational::integer(-1).unwrap().pow(-3),
        Rational::integer(-1)
    );
}

fn rational_limit() -> i128 {
    super::rational::LIMIT
}

#[test]
fn story_requests_are_recognized_conservatively() {
    for request in [
        "tell me a story",
        "Tell me a bedtime story about a dragon.",
        "please tell us a short funny story about a cat who flies",
        "can you make up a story with a robot",
        "read me a little bedtime story",
        "i want a story about the moon",
    ] {
        assert!(is_story(request), "{request}");
    }
    for request in [
        "tell me a joke",
        "what is a story",
        "tell me a story about",
        "tell me a scary long bedtime story",
        "tell me a story now",
        "tell me about stories",
        "a story about a dragon",
        "story",
    ] {
        assert!(!is_story(request), "{request}");
    }
}

#[test]
fn math_answers_are_checked_against_the_exact_result() {
    let expected = |question: &str| Expected::of(question).unwrap_or_else(|| panic!("{question}"));
    let product = expected("What is 37 times 48?");
    assert!(product.agrees("37 times 48 is 1,776."));
    assert!(
        product.agrees("Thirty-seven times forty-eight is one thousand seven hundred seventy-six.")
    );
    assert!(product.agrees("That's a big one! It is 1776."));
    assert!(product.agrees("Let's count together!"));
    assert!(!product.agrees("37 times 48 is 1,767."));
    assert!(!product.agrees("It is 1776. You can check it with 2 hands."));
    assert!(!product.agrees("The answer is one thousand."));
    assert!(!product.agrees("It is 1775.6."));
    let third = expected("what is 10 divided by 3");
    assert!(third.agrees("It is about 3.33."));
    assert!(third.agrees("It is 10/3."));
    assert!(!third.agrees("It is about 3.4."));
    assert!(!third.agrees("It is 3."));
    let negative = expected("what is 3 minus 5");
    assert!(negative.agrees("3 minus 5 is -2."));
    assert!(negative.agrees("The answer is minus 2."));
    assert!(negative.agrees("It is negative two."));
    assert!(!negative.agrees("3 - 5 = 2"));
    assert!(!negative.agrees("seven minus five is two"));
    let equation = expected("Solve 2x + 3 = 7");
    assert!(equation.agrees("Take 3 from both sides, then divide by 2: x = 2."));
    assert!(!equation.agrees("x = 5"));
    assert!(!equation.agrees("x = -2"));
    assert!(expected("if 3(x - 1) = x + 5 what is x").agrees("x is 4"));
    assert!(expected("solve x / 4 = 2 for x").agrees("x = 8"));
    assert!(expected("what is x if 10% of x = 3").agrees("x = 30"));
    assert!(expected("find x if x times 2 squared = 9 minus 2 times 4").agrees("x = 0.25"));
    assert!(expected("find x when x ^ 1 = 9").agrees("x = 9"));
    assert!(expected("solve for x: 2 ^ 3 x = square root of 16").agrees("x = 0.5"));
    assert!(expected("what is the square root of 144").agrees("It is 12."));
    // Only what the calculator reads with certainty is checked.
    for question in [
        "Why is the sky blue?",
        "If I have 3 apples and eat 1, how many are left?",
        "what is 10 divided by 0",
        "what is the square root of 2",
        "solve x times x = 4",
        "find x if x squared = 1",
        "solve 2x = 2x",
        "solve x = 1 = 1",
        "solve 1 / x = 2",
        "solve 2 = 2",
        "solve (x + 1) ^ 2 = 4",
        "solve square root of x = 3",
        "solve x ^ 0.5 = 3",
        "solve x + 2 =",
        "solve x + 10 ^ 18 * 10 = 1",
    ] {
        assert_eq!(Expected::of(question), None, "{question}");
    }
    assert_eq!(
        Expected::of(&format!("what is {}", "1 + ".repeat(60))),
        None
    );
}

#[test]
fn failures_anywhere_in_a_calculation_reach_the_answer() {
    for request in [
        "(1 / 0) + 1",
        "1 - 1 / 0",
        "2 * (1 / 0)",
        "(1 / 0) * 2",
        "(1 / 0) / 2",
        "-(1 / 0)",
        "square root of (1 / 0)",
        "(1 / 0) percent",
        "(1 / 0) ^ 2",
        "2 ^ (1 / 0)",
        "(1 / 0) percent of 5",
        "5 percent of (1 / 0)",
        "(square root of 2) / 0",
    ] {
        assert_eq!(
            calculation(request),
            Some(Err(Failure::DivisionByZero)),
            "{request}"
        );
    }
    for request in [
        "1 +",
        "1 *",
        "1 /",
        "-",
        "+",
        "square root of",
        "2 ^",
        "(",
        "()",
        "5 percent of",
        "squared",
        "1 2",
        "times 2",
        "1 ) + 2",
    ] {
        assert_eq!(calculation(request), None, "{request}");
    }
    assert_eq!(calculation("+5 - +2"), Some(Ok(exact(3, 1))));
    assert_eq!(
        calculation("(square root of 2) * 0"),
        Some(Ok(Value::Approx(0.0)))
    );
    assert_eq!(
        calculation("10 to the power of 18 + 10 to the power of 18"),
        Some(Err(Failure::TooBig))
    );
    for question in [
        "solve x + 1 / 0 = 2",
        "solve 2 ^ x = 4",
        "solve -(x * x) = 1",
        "solve x = 1 / 0",
        "solve (x * x) + 1 = 2",
        "solve x + (x * x) = 2",
        "solve x - (x * x) = 2",
        "solve x / (x + 1) = 2",
        "solve (x * x) / 2 = 2",
        "solve (x * x) percent = 2",
        "solve square root of 2 + x = 2",
        "solve x ^ (x * x) = 2",
        "solve (x * x) ^ 1 = 2",
        "solve 10 ^ 18 * 10 * x = 2",
        "solve x * 10 ^ 18 * 10 = 2",
        "solve -(10 ^ 18 * 10 * x) = 2",
        "solve x + 10 ^ 18 * 10 = 2",
        "solve x - 1 =",
        "solve = x",
    ] {
        assert_eq!(Expected::of(question), None, "{question}");
    }
    let expected = |question: &str| Expected::of(question).unwrap_or_else(|| panic!("{question}"));
    assert!(expected("solve -x + 4 = 1").agrees("x = 3"));
    assert!(expected("solve 50 percent of x = 4").agrees("x = 8"));
    assert!(expected("solve (2 + 1) x = 9").agrees("x = 3"));
    assert!(expected("solve x * 3 = 2 ^ -1 * 3").agrees("x = 0.5"));
}

#[test]
fn reading_requests_are_recognized_exactly() {
    use super::reading::{task, ReadingTask::*};
    for request in [
        "read this",
        "Read this.",
        "read this page",
        "please read this",
        "can you read this for me please",
        "read this to me",
        "what does this say",
        "What does this page say?",
    ] {
        assert_eq!(task(request), Some(ReadOut), "{request}");
    }
    for request in [
        "help me with this",
        "could you help me with this page",
        "solve this",
        "help me solve this please",
        "what is the answer to this",
        "what's the answer to this?",
    ] {
        assert_eq!(task(request), Some(Help), "{request}");
    }
    // Near misses are ordinary questions, stories or basic actions.
    for request in [
        "read",
        "read me a story",
        "read this book about dragons",
        "read that",
        "what does this word mean",
        "what does it say",
        "help me",
        "help me with my homework",
        "solve this equation 2x = 4",
        "solve 2x + 3 = 7",
        "what is the answer",
        "what is this",
        "this",
        "",
    ] {
        assert_eq!(task(request), None, "{request}");
    }
    assert_eq!(task(&format!("read this {}", "please ".repeat(40))), None);
    // Reading phrases are not basic actions or stories.
    for request in ["read this", "solve this", "what is the answer to this"] {
        assert_eq!(intent(request), None, "{request}");
        assert!(!is_story(request), "{request}");
    }
}

#[test]
fn text_read_from_a_page_is_cleaned_bounded_and_judged_readable() {
    use super::reading::{clean, readable, MAX_READING_BYTES};
    assert_eq!(
        clean("The quick brown fox jum-\nped over\n\nthe lazy dog. | ~~ __\n"),
        "The quick brown fox jumped over the lazy dog."
    );
    assert_eq!(clean("  37 × 48 =  \n\u{0007}?"), "37 × 48 =");
    assert_eq!(clean("2x + 3 = 7"), "2x + 3 = 7");
    assert_eq!(clean("It\u{2019}s \u{201c}fun\u{201d}!"), "It's \"fun\"!");
    assert_eq!(clean("|||\n~~~\n"), "");
    let long = "word ".repeat(400);
    let cleaned = clean(&long);
    assert!(cleaned.len() <= MAX_READING_BYTES);
    assert!(cleaned.ends_with("word"));
    for raw in ["a-\nb  c", &long, "x | y", "  The end.  "] {
        let once = clean(raw);
        assert_eq!(clean(&once), once, "{raw}");
    }
    assert!(readable("The cat sat."));
    assert!(readable("2 + 2 ="));
    assert!(!readable(""));
    assert!(!readable("ab"));
    assert!(!readable("a - = + . ,"));
}

#[test]
fn help_with_a_page_keeps_the_page_and_its_arithmetic_is_known() {
    use super::reading::{help_question, page_of};
    let question = help_question("solve this", "2x + 3 = 7");
    assert_eq!(question, "Solve this.\n\nThe page says:\n2x + 3 = 7");
    assert_eq!(page_of(&question), Some("2x + 3 = 7"));
    assert_eq!(page_of("Why is the sky blue?"), None);
    let page = |text: &str| Expected::of_page(text).unwrap_or_else(|| panic!("{text}"));
    assert!(page("2x + 3 = 7").agrees("x is 2"));
    assert!(!page("2x + 3 = 7").agrees("x is 3"));
    assert!(page("37 x 48 =").agrees("1776"));
    assert!(page("What is 12 + 5?").agrees("17"));
    assert!(page("solve 3(x - 1) = x + 5").agrees("x = 4"));
    for text in [
        "The cat sat on the mat.",
        "x squared = 4",
        "",
        &"1 + ".repeat(80),
    ] {
        assert_eq!(Expected::of_page(text), None, "{text}");
    }
}
