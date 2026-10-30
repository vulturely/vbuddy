//! Exact fractions with bounded size. Every value stays within `LIMIT` in numerator and
//! denominator, so products of two values always fit in `i128` and no step can overflow
//! or run long.
use super::calculator::Failure;
use std::cmp::Ordering;

/// The largest numerator or denominator, 10^18. Anything larger is "too big".
pub const LIMIT: i128 = 1_000_000_000_000_000_000;
/// The largest power worked out exactly; larger ones are too big unless the base is 0 or ±1.
const MAX_EXPONENT: i128 = 128;

/// A reduced fraction with a positive denominator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    numerator: i128,
    denominator: i128,
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Rational {
    pub const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };

    /// `numerator / denominator`, reduced and within `LIMIT`.
    pub fn new(numerator: i128, denominator: i128) -> Result<Self, Failure> {
        if denominator == 0 {
            return Err(Failure::DivisionByZero);
        }
        let divisor = gcd(numerator, denominator);
        let sign = denominator.signum();
        let (numerator, denominator) = (numerator / divisor * sign, denominator / divisor * sign);
        if numerator.abs() > LIMIT || denominator > LIMIT {
            return Err(Failure::TooBig);
        }
        Ok(Self {
            numerator,
            denominator,
        })
    }

    pub fn integer(value: i128) -> Result<Self, Failure> {
        Self::new(value, 1)
    }

    pub fn numerator(self) -> i128 {
        self.numerator
    }
    pub fn denominator(self) -> i128 {
        self.denominator
    }
    pub fn is_zero(self) -> bool {
        self.numerator == 0
    }
    pub fn is_integer(self) -> bool {
        self.denominator == 1
    }

    // Both values are within LIMIT (10^18), so each product is below 10^36 and each sum of
    // two products below 2·10^36: well inside i128 (about 1.7·10^38).
    pub fn checked_add(self, other: Self) -> Result<Self, Failure> {
        Self::new(
            self.numerator * other.denominator + other.numerator * self.denominator,
            self.denominator * other.denominator,
        )
    }
    pub fn checked_sub(self, other: Self) -> Result<Self, Failure> {
        self.checked_add(-other)
    }
    pub fn checked_mul(self, other: Self) -> Result<Self, Failure> {
        Self::new(
            self.numerator * other.numerator,
            self.denominator * other.denominator,
        )
    }
    pub fn checked_div(self, other: Self) -> Result<Self, Failure> {
        if other.is_zero() {
            return Err(Failure::DivisionByZero);
        }
        Self::new(
            self.numerator * other.denominator,
            self.denominator * other.numerator,
        )
    }

    /// `self` to a whole-number power, by repeated squaring within `LIMIT`.
    pub fn pow(self, exponent: i128) -> Result<Self, Failure> {
        if exponent < 0 {
            return Self::integer(1)?.checked_div(self.pow(-exponent)?);
        }
        match self.numerator {
            0 if exponent == 0 => return Self::integer(1),
            0 => return Ok(Self::ZERO),
            1 | -1 if self.denominator == 1 => {
                let odd = exponent % 2 == 1;
                return Self::integer(if odd { self.numerator } else { 1 });
            }
            _ if exponent > MAX_EXPONENT => return Err(Failure::TooBig),
            _ => (),
        }
        let (mut result, mut base, mut exponent) = (Self::integer(1)?, self, exponent);
        while exponent > 0 {
            if exponent % 2 == 1 {
                result = result.checked_mul(base)?;
            }
            exponent /= 2;
            if exponent > 0 {
                base = base.checked_mul(base)?;
            }
        }
        Ok(result)
    }

    /// The exact square root, when numerator and denominator are both perfect squares.
    pub fn sqrt(self) -> Option<Self> {
        let root = |value: i128| {
            let guess = (value as f64).sqrt().round() as i128;
            (guess.saturating_sub(1)..=guess.saturating_add(1)).find(|candidate| {
                *candidate >= 0 && candidate.checked_mul(*candidate) == Some(value)
            })
        };
        if self.numerator < 0 {
            return None;
        }
        Some(Self {
            numerator: root(self.numerator)?,
            denominator: root(self.denominator)?,
        })
    }

    pub fn to_f64(self) -> f64 {
        self.numerator as f64 / self.denominator as f64
    }

    /// The value written out, when it ends within `places` decimal places.
    pub fn decimal(self, places: u32) -> Option<String> {
        let digits = (0..=places.min(18)).find(|d| 10_i128.pow(*d) % self.denominator == 0)?;
        let scale = 10_i128.pow(digits);
        let scaled = (self.numerator * (scale / self.denominator)).abs();
        let sign = if self.numerator < 0 { "-" } else { "" };
        let (whole, fraction) = (scaled / scale, scaled % scale);
        Some(if digits == 0 {
            format!("{sign}{whole}")
        } else {
            format!("{sign}{whole}.{fraction:0width$}", width = digits as usize)
        })
    }

    /// A written decimal such as `1776`, `3.25` or `-0.5`; `None` when it is not one or is
    /// too long to be exact here.
    pub fn parse_decimal(text: &str) -> Option<Self> {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        if whole.is_empty()
            || whole.len() + fraction.len() > 18
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
            || (digits.contains('.') && fraction.is_empty())
        {
            return None;
        }
        let numerator: i128 = format!("{whole}{fraction}").parse().ok()?;
        let value = Self::new(numerator, 10_i128.pow(fraction.len() as u32)).ok()?;
        Some(if negative { -value } else { value })
    }
}

impl std::ops::Neg for Rational {
    type Output = Self;
    fn neg(self) -> Self {
        Self {
            numerator: -self.numerator,
            ..self
        }
    }
}
impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.numerator * other.denominator).cmp(&(other.numerator * self.denominator))
    }
}
