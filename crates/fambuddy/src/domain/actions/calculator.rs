//! The FamBuddy's calculator: exact arithmetic on a spoken or typed question, read by a
//! small parser (never evaluated as code). Input, nesting and every value are bounded,
//! so an answer is found in a few steps or refused.
use super::{
    rational::{Rational, LIMIT},
    words::{number, starts},
};

/// The most symbols one calculation may have ("37 times 48" has three).
pub const MAX_TOKENS: usize = 48;

/// Why a calculation has no number for an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    DivisionByZero,
    /// A value grew past `rational::LIMIT` (10^18).
    TooBig,
    NegativeRoot,
    /// A power that is not a whole number.
    FractionalPower,
}

/// A result: exact, or a decimal approximation (only square roots that do not end).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Exact(Rational),
    Approx(f64),
}

/// How words read: in a calculation "x" means times; in an equation it is the unknown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Calculation,
    Equation,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Number(Rational),
    Unknown,
    Plus,
    Minus,
    Times,
    Divide,
    Power,
    Squared,
    Cubed,
    Percent,
    Of,
    Root,
    Open,
    Close,
    Equals,
}

/// Word phrases and the symbol each stands for. Longer phrases come first.
const PHRASES: &[(&[&str], Token)] = &[
    (&["raised", "to", "the", "power", "of"], Token::Power),
    (&["to", "the", "power", "of"], Token::Power),
    (&["the", "square", "root", "of"], Token::Root),
    (&["square", "root", "of"], Token::Root),
    (&["multiplied", "by"], Token::Times),
    (&["divided", "by"], Token::Divide),
    (&["is", "equal", "to"], Token::Equals),
    (&["take", "away"], Token::Minus),
    (&["per", "cent"], Token::Percent),
    (&["plus"], Token::Plus),
    (&["+"], Token::Plus),
    (&["minus"], Token::Minus),
    (&["negative"], Token::Minus),
    (&["-"], Token::Minus),
    (&["times"], Token::Times),
    (&["*"], Token::Times),
    (&["over"], Token::Divide),
    (&["/"], Token::Divide),
    (&["^"], Token::Power),
    (&["squared"], Token::Squared),
    (&["cubed"], Token::Cubed),
    (&["percent"], Token::Percent),
    (&["%"], Token::Percent),
    (&["of"], Token::Of),
    (&["sqrt"], Token::Root),
    (&["("], Token::Open),
    (&[")"], Token::Close),
    (&["="], Token::Equals),
    (&["equals"], Token::Equals),
];

fn tokens(words: &[String], mode: Mode) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = words;
    while !rest.is_empty() {
        if tokens.len() >= MAX_TOKENS {
            return None;
        }
        let (token, used) = if rest[0] == "x" {
            let token = match mode {
                Mode::Calculation => Token::Times,
                Mode::Equation => Token::Unknown,
            };
            (token, 1)
        } else if let Some((value, used, _)) = number(rest) {
            (Token::Number(value), used)
        } else {
            let (phrase, token) = PHRASES.iter().find(|(phrase, _)| starts(rest, phrase))?;
            (*token, phrase.len())
        };
        tokens.push(token);
        rest = &rest[used..];
    }
    Some(tokens)
}

#[derive(Debug)]
enum Expr {
    Number(Rational),
    Unknown,
    Negate(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Subtract(Box<Expr>, Box<Expr>),
    Multiply(Box<Expr>, Box<Expr>),
    Divide(Box<Expr>, Box<Expr>),
    Power(Box<Expr>, Box<Expr>),
    Root(Box<Expr>),
    Percent(Box<Expr>),
}

/// A recursive-descent reader of a token list. Nesting is bounded by the token count.
struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    mode: Mode,
}

impl Parser<'_> {
    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.at).copied()
    }
    fn eat(&mut self, token: Token) -> bool {
        let found = self.peek() == Some(token);
        self.at += usize::from(found);
        found
    }
    /// sum := product (("+" | "-") product)*
    fn sum(&mut self) -> Option<Expr> {
        let mut left = self.product()?;
        loop {
            left = if self.eat(Token::Plus) {
                Expr::Add(Box::new(left), Box::new(self.product()?))
            } else if self.eat(Token::Minus) {
                Expr::Subtract(Box::new(left), Box::new(self.product()?))
            } else {
                return Some(left);
            };
        }
    }
    /// product := unary (("*" | "/") unary | implicit unary)*; in an equation "2x" and
    /// "2(x + 1)" multiply.
    fn product(&mut self) -> Option<Expr> {
        let mut left = self.unary()?;
        loop {
            left = if self.eat(Token::Times) {
                Expr::Multiply(Box::new(left), Box::new(self.unary()?))
            } else if self.eat(Token::Divide) {
                Expr::Divide(Box::new(left), Box::new(self.unary()?))
            } else if self.mode == Mode::Equation
                && matches!(self.peek(), Some(Token::Unknown | Token::Open))
            {
                Expr::Multiply(Box::new(left), Box::new(self.unary()?))
            } else {
                return Some(left);
            };
        }
    }
    /// unary := "-" unary | "+" unary | "square root of" unary | power
    fn unary(&mut self) -> Option<Expr> {
        if self.eat(Token::Minus) {
            return Some(Expr::Negate(Box::new(self.unary()?)));
        }
        if self.eat(Token::Plus) {
            return self.unary();
        }
        if self.eat(Token::Root) {
            return Some(Expr::Root(Box::new(self.unary()?)));
        }
        self.power()
    }
    /// power := postfix ("^" unary)?, so powers group from the right.
    fn power(&mut self) -> Option<Expr> {
        let base = self.postfix()?;
        if self.eat(Token::Power) {
            return Some(Expr::Power(Box::new(base), Box::new(self.unary()?)));
        }
        Some(base)
    }
    /// postfix := primary ("squared" | "cubed" | "percent" ("of" unary)?)*
    fn postfix(&mut self) -> Option<Expr> {
        let mut value = self.primary()?;
        loop {
            value = if self.eat(Token::Squared) {
                Expr::Power(
                    Box::new(value),
                    Box::new(Expr::Number(Rational::integer(2).ok()?)),
                )
            } else if self.eat(Token::Cubed) {
                Expr::Power(
                    Box::new(value),
                    Box::new(Expr::Number(Rational::integer(3).ok()?)),
                )
            } else if self.eat(Token::Percent) {
                let share = Expr::Percent(Box::new(value));
                if self.eat(Token::Of) {
                    Expr::Multiply(Box::new(share), Box::new(self.unary()?))
                } else {
                    share
                }
            } else {
                return Some(value);
            };
        }
    }
    /// primary := number | unknown | "(" sum ")"
    fn primary(&mut self) -> Option<Expr> {
        match self.peek()? {
            Token::Number(value) => {
                self.at += 1;
                Some(Expr::Number(value))
            }
            Token::Unknown => {
                self.at += 1;
                Some(Expr::Unknown)
            }
            Token::Open => {
                self.at += 1;
                let inner = self.sum()?;
                self.eat(Token::Close).then_some(inner)
            }
            _ => None,
        }
    }
}

/// Reads all of `tokens` as one expression.
fn parse(tokens: &[Token], mode: Mode) -> Option<Expr> {
    let mut parser = Parser {
        tokens,
        at: 0,
        mode,
    };
    let expr = parser.sum()?;
    (parser.at == tokens.len()).then_some(expr)
}

fn approx(value: f64) -> Result<Value, Failure> {
    if value.is_finite() && value.abs() <= LIMIT as f64 {
        Ok(Value::Approx(value))
    } else {
        Err(Failure::TooBig)
    }
}
impl Value {
    pub fn to_f64(self) -> f64 {
        match self {
            Self::Exact(value) => value.to_f64(),
            Self::Approx(value) => value,
        }
    }
    fn is_zero(self) -> bool {
        self.to_f64() == 0.0
    }
    /// Combines two values exactly when both are exact.
    fn combine(
        self,
        other: Self,
        exact: fn(Rational, Rational) -> Result<Rational, Failure>,
        inexact: fn(f64, f64) -> f64,
    ) -> Result<Self, Failure> {
        match (self, other) {
            (Self::Exact(a), Self::Exact(b)) => exact(a, b).map(Self::Exact),
            (a, b) => approx(inexact(a.to_f64(), b.to_f64())),
        }
    }
}

fn evaluate(expr: &Expr) -> Result<Value, Failure> {
    Ok(match expr {
        Expr::Number(value) => Value::Exact(*value),
        // A calculation never contains the unknown; an equation is solved instead.
        Expr::Unknown => return Err(Failure::TooBig),
        Expr::Negate(inner) => match evaluate(inner)? {
            Value::Exact(value) => Value::Exact(-value),
            Value::Approx(value) => Value::Approx(-value),
        },
        Expr::Add(a, b) => {
            evaluate(a)?.combine(evaluate(b)?, Rational::checked_add, |a, b| a + b)?
        }
        Expr::Subtract(a, b) => {
            evaluate(a)?.combine(evaluate(b)?, Rational::checked_sub, |a, b| a - b)?
        }
        Expr::Multiply(a, b) => {
            evaluate(a)?.combine(evaluate(b)?, Rational::checked_mul, |a, b| a * b)?
        }
        Expr::Divide(a, b) => {
            let (a, b) = (evaluate(a)?, evaluate(b)?);
            if b.is_zero() {
                return Err(Failure::DivisionByZero);
            }
            a.combine(b, Rational::checked_div, |a, b| a / b)?
        }
        Expr::Power(base, exponent) => {
            let Value::Exact(exponent) = evaluate(exponent)? else {
                return Err(Failure::FractionalPower);
            };
            if !exponent.is_integer() {
                return Err(Failure::FractionalPower);
            }
            match evaluate(base)? {
                Value::Exact(base) => Value::Exact(base.pow(exponent.numerator())?),
                Value::Approx(_) if exponent.numerator().abs() > 64 => return Err(Failure::TooBig),
                Value::Approx(base) => approx(base.powi(exponent.numerator() as i32))?,
            }
        }
        Expr::Root(inner) => match evaluate(inner)? {
            value if value.to_f64() < 0.0 => return Err(Failure::NegativeRoot),
            Value::Exact(value) => match value.sqrt() {
                Some(root) => Value::Exact(root),
                None => approx(value.to_f64().sqrt())?,
            },
            Value::Approx(value) => approx(value.sqrt())?,
        },
        Expr::Percent(inner) => evaluate(inner)?.combine(
            Value::Exact(Rational::integer(100)?),
            Rational::checked_div,
            |a, b| a / b,
        )?,
    })
}

/// True when the expression does something: a bare number is not a calculation.
fn operates(expr: &Expr) -> bool {
    !matches!(expr, Expr::Number(_))
}

/// The value of a whole calculation in `words`, or `None` when they are not one (any
/// word the calculator does not know, or a bare number).
pub fn calculate(words: &[String]) -> Option<Result<Value, Failure>> {
    let tokens = tokens(words, Mode::Calculation)?;
    let expr = parse(&tokens, Mode::Calculation)?;
    operates(&expr).then(|| evaluate(&expr))
}

/// `a·x + b`: what one side of a linear equation comes to.
#[derive(Clone, Copy)]
struct Linear {
    a: Rational,
    b: Rational,
}
impl Linear {
    fn constant(self) -> Option<Rational> {
        self.a.is_zero().then_some(self.b)
    }
    fn scale(self, factor: Rational) -> Option<Self> {
        Some(Self {
            a: self.a.checked_mul(factor).ok()?,
            b: self.b.checked_mul(factor).ok()?,
        })
    }
}

/// An exact linear reading of an expression; `None` for anything else (x times x, x in a
/// denominator, a root that does not end, a value too big).
fn linear(expr: &Expr) -> Option<Linear> {
    let constant = |value| Linear {
        a: Rational::ZERO,
        b: value,
    };
    Some(match expr {
        Expr::Number(value) => constant(*value),
        Expr::Unknown => Linear {
            a: Rational::integer(1).ok()?,
            b: Rational::ZERO,
        },
        Expr::Negate(inner) => linear(inner)?.scale(Rational::integer(-1).ok()?)?,
        Expr::Add(a, b) | Expr::Subtract(a, b) => {
            let (a_side, mut b_side) = (linear(a)?, linear(b)?);
            if matches!(expr, Expr::Subtract(..)) {
                b_side = b_side.scale(Rational::integer(-1).ok()?)?;
            }
            Linear {
                a: a_side.a.checked_add(b_side.a).ok()?,
                b: a_side.b.checked_add(b_side.b).ok()?,
            }
        }
        Expr::Multiply(a, b) => {
            let (a, b) = (linear(a)?, linear(b)?);
            match (a.constant(), b.constant()) {
                (Some(factor), _) => b.scale(factor)?,
                (_, Some(factor)) => a.scale(factor)?,
                _ => return None,
            }
        }
        Expr::Divide(a, b) => {
            let divisor = linear(b)?.constant().filter(|value| !value.is_zero())?;
            linear(a)?.scale(Rational::integer(1).ok()?.checked_div(divisor).ok()?)?
        }
        Expr::Power(base, exponent) => {
            let exponent = linear(exponent)?
                .constant()
                .filter(|value| value.is_integer())?;
            let base = linear(base)?;
            match base.constant() {
                Some(value) => constant(value.pow(exponent.numerator()).ok()?),
                None if exponent == Rational::integer(1).ok()? => base,
                None => return None,
            }
        }
        Expr::Root(inner) => constant(linear(inner)?.constant()?.sqrt()?),
        Expr::Percent(inner) => linear(inner)?.scale(Rational::new(1, 100).ok()?)?,
    })
}

/// The value of the unknown `x` in a linear equation in `words` ("2x + 3 = 7"), or
/// `None` when they are not exactly one such equation with exactly one solution.
pub fn solve(words: &[String]) -> Option<Rational> {
    let tokens = tokens(words, Mode::Equation)?;
    let split = tokens.iter().position(|token| *token == Token::Equals)?;
    let (left, right) = (&tokens[..split], &tokens[split + 1..]);
    if right.contains(&Token::Equals) || !tokens.contains(&Token::Unknown) {
        return None;
    }
    let (left, right) = (
        linear(&parse(left, Mode::Equation)?)?,
        linear(&parse(right, Mode::Equation)?)?,
    );
    let a = left.a.checked_sub(right.a).ok()?;
    let b = right.b.checked_sub(left.b).ok()?;
    b.checked_div(a).ok()
}

/// How a result is said: whole or short decimals exactly, anything else to three places.
pub fn spoken(value: Value) -> String {
    if let Value::Exact(exact) = value {
        if let Some(decimal) = exact.decimal(6) {
            return decimal;
        }
    }
    let rounded = format!("{:.3}", value.to_f64());
    let rounded = rounded.trim_end_matches('0').trim_end_matches('.');
    format!("about {}", if rounded == "-0" { "0" } else { rounded })
}

/// What the FamBuddy says for a calculation.
pub fn reply(result: Result<Value, Failure>) -> String {
    match result {
        Ok(value) => format!("The answer is {}.", spoken(value)),
        Err(Failure::DivisionByZero) => {
            "You can't divide by zero, so that one has no answer.".into()
        }
        Err(Failure::TooBig) => "That number is too big for me to work out.".into(),
        Err(Failure::NegativeRoot) => "I can't find the square root of a negative number.".into(),
        Err(Failure::FractionalPower) => {
            "I can only work out powers that are whole numbers.".into()
        }
    }
}
