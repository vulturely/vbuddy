//! The PIN a grown-up enters on a Buddy's own screen. Only a salted, slow hash is kept,
//! and repeated wrong guesses lock the screen for a while.
use super::Error;
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use ring::{
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::num::NonZeroU32;

const ALGORITHM: pbkdf2::Algorithm = pbkdf2::PBKDF2_HMAC_SHA256;
const SCHEME: &str = "pbkdf2-sha256";
const ITERATIONS: u32 = MIN_ITERATIONS;
const MIN_ITERATIONS: u32 = 100_000;
const SALT_LEN: usize = 16;
const HASH_LEN: usize = 32;
/// Wrong PINs in a row before the screen locks.
pub const MAX_FAILURES: u32 = 5;
/// How long the first lock lasts, in seconds; each further lock without a correct PIN
/// in between lasts twice as long, up to [`MAX_LOCK_SECONDS`].
pub const LOCK_SECONDS: i64 = 5 * 60;
/// The longest lock, in seconds.
pub const MAX_LOCK_SECONDS: i64 = 24 * 60 * 60;

/// A screen PIN is four to eight ASCII digits.
pub fn validate(pin: &str) -> Result<(), Error> {
    if (4..=8).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err(Error::Invalid)
    }
}

/// Validates and hashes a PIN as `pbkdf2-sha256$<iterations>$<salt>$<hash>` (unpadded base64).
pub fn hash(pin: &str) -> Result<String, Error> {
    validate(pin)?;
    let mut salt = [0u8; SALT_LEN];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(|_| Error::Storage)?;
    Ok(encode(pin, &salt, ITERATIONS))
}

fn encode(pin: &str, salt: &[u8], iterations: u32) -> String {
    let mut derived = [0u8; HASH_LEN];
    let rounds = NonZeroU32::new(iterations).unwrap_or(NonZeroU32::MIN);
    pbkdf2::derive(ALGORITHM, rounds, salt, pin.as_bytes(), &mut derived);
    format!(
        "{SCHEME}${iterations}${}${}",
        STANDARD_NO_PAD.encode(salt),
        STANDARD_NO_PAD.encode(derived)
    )
}

/// Whether `pin` matches a stored hash, compared in constant time. A malformed or
/// weaker-than-allowed record never matches.
pub fn verify(pin: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    let [SCHEME, iterations, salt, derived] = parts.as_slice() else {
        return false;
    };
    let (Some(iterations), Ok(salt), Ok(derived)) = (
        iterations
            .parse::<u32>()
            .ok()
            .filter(|n| *n >= MIN_ITERATIONS)
            .and_then(NonZeroU32::new),
        STANDARD_NO_PAD.decode(salt),
        STANDARD_NO_PAD.decode(derived),
    ) else {
        return false;
    };
    pbkdf2::verify(ALGORITHM, iterations, &salt, pin.as_bytes(), &derived).is_ok()
}

/// Consecutive wrong PINs and the unix second the lock ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attempts {
    pub failures: u32,
    pub locked_until: i64,
}

impl Attempts {
    pub fn locked(&self, now: i64) -> bool {
        now < self.locked_until
    }

    /// Applies one attempt at `now`. While locked every attempt is refused without
    /// checking the PIN. A correct PIN clears the count; every fifth wrong one in a row
    /// locks the screen, for [`LOCK_SECONDS`] the first time and twice as long each time
    /// after, so guessing a short PIN takes far longer than days.
    pub fn attempt(self, now: i64, correct: impl FnOnce() -> bool) -> (Result<(), Error>, Self) {
        if self.locked(now) {
            return (Err(Error::Locked), self);
        }
        if correct() {
            return (Ok(()), Self::default());
        }
        let failures = self.failures.saturating_add(1);
        if failures.is_multiple_of(MAX_FAILURES) {
            let doublings = (failures / MAX_FAILURES - 1).min(16);
            let locked = Self {
                failures,
                locked_until: now + (LOCK_SECONDS << doublings).min(MAX_LOCK_SECONDS),
            };
            return (Err(Error::Locked), locked);
        }
        let next = Self {
            failures,
            locked_until: self.locked_until,
        };
        (Err(Error::WrongScreenPin), next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_four_to_eight_ascii_digits_are_pins() {
        for pin in ["1234", "00000000", "987654"] {
            assert!(validate(pin).is_ok(), "{pin}");
        }
        for pin in ["", "123", "123456789", "12a4", " 1234", "１２３４", "12.4"] {
            assert!(matches!(validate(pin), Err(Error::Invalid)), "{pin}");
        }
        assert!(matches!(hash("12"), Err(Error::Invalid)));
    }

    #[test]
    fn hashes_are_salted_self_describing_and_verify_only_the_pin() {
        let stored = hash("2468").unwrap();
        let parts: Vec<&str> = stored.split('$').collect();
        assert_eq!(parts[0], "pbkdf2-sha256");
        assert!(parts[1].parse::<u32>().unwrap() >= 100_000);
        assert_eq!(STANDARD_NO_PAD.decode(parts[2]).unwrap().len(), 16);
        assert_eq!(STANDARD_NO_PAD.decode(parts[3]).unwrap().len(), 32);
        assert!(!stored.contains("2468"));
        assert!(verify("2468", &stored));
        assert!(!verify("2469", &stored));
        assert!(!verify("", &stored));
        // A fresh salt every time.
        assert_ne!(hash("2468").unwrap(), stored);
    }

    #[test]
    fn malformed_or_weak_records_never_match() {
        let salt = [3u8; 16];
        let weak = encode("1234", &salt, 1_000);
        assert!(!verify("1234", &weak));
        let strong = encode("1234", &salt, MIN_ITERATIONS);
        assert!(verify("1234", &strong));
        let (b64_salt, b64_hash) = {
            let parts: Vec<&str> = strong.split('$').collect();
            (parts[2].to_owned(), parts[3].to_owned())
        };
        for record in [
            String::new(),
            "1234".into(),
            format!("pbkdf2-sha1$100000${b64_salt}${b64_hash}"),
            format!("pbkdf2-sha256$lots${b64_salt}${b64_hash}"),
            format!("pbkdf2-sha256$0${b64_salt}${b64_hash}"),
            format!("pbkdf2-sha256$100000$!!${b64_hash}"),
            format!("pbkdf2-sha256$100000${b64_salt}$!!"),
            format!("{strong}$extra"),
        ] {
            assert!(!verify("1234", &record), "{record}");
        }
    }

    #[test]
    fn five_wrong_pins_in_a_row_lock_for_five_minutes() {
        let now = 1_000;
        let mut state = Attempts::default();
        for failures in 1..MAX_FAILURES {
            let (result, next) = state.attempt(now, || false);
            assert!(matches!(result, Err(Error::WrongScreenPin)));
            assert_eq!(next.failures, failures);
            assert!(!next.locked(now));
            state = next;
        }
        let (result, locked) = state.attempt(now, || false);
        assert!(matches!(result, Err(Error::Locked)));
        assert_eq!(
            locked,
            Attempts {
                failures: MAX_FAILURES,
                locked_until: now + LOCK_SECONDS
            }
        );
        // Even the right PIN is refused, and not checked, while locked.
        let (result, still) = locked.attempt(now + LOCK_SECONDS - 1, || unreachable!());
        assert!(matches!(result, Err(Error::Locked)));
        assert_eq!(still, locked);
        // Once the lock ends the right PIN works again.
        let (result, cleared) = locked.attempt(now + LOCK_SECONDS, || true);
        assert!(result.is_ok());
        assert_eq!(cleared, Attempts::default());
    }

    #[test]
    fn a_correct_pin_resets_the_count() {
        let state = Attempts {
            failures: MAX_FAILURES - 1,
            locked_until: 0,
        };
        let (result, next) = state.attempt(50, || true);
        assert!(result.is_ok());
        assert_eq!(next, Attempts::default());
        // After an expired lock, a wrong PIN counts on rather than relocking at once.
        let expired = Attempts {
            failures: MAX_FAILURES,
            locked_until: 40,
        };
        let (result, next) = expired.attempt(50, || false);
        assert!(matches!(result, Err(Error::WrongScreenPin)));
        assert_eq!(next.failures, MAX_FAILURES + 1);
        assert!(!next.locked(50));
    }

    #[test]
    fn each_further_lock_lasts_twice_as_long_up_to_a_day() {
        let mut state = Attempts::default();
        let mut now = 0;
        let mut locks = vec![];
        for _ in 0..(MAX_FAILURES * 12) {
            let (result, next) = state.attempt(now, || false);
            if matches!(result, Err(Error::Locked)) {
                locks.push(next.locked_until - now);
                now = next.locked_until;
            }
            state = next;
        }
        assert_eq!(
            &locks[..3],
            [LOCK_SECONDS, 2 * LOCK_SECONDS, 4 * LOCK_SECONDS]
        );
        assert_eq!(*locks.last().unwrap(), MAX_LOCK_SECONDS);
        // A correct PIN starts over.
        let (result, cleared) = state.attempt(now, || true);
        assert!(result.is_ok());
        assert_eq!(cleared, Attempts::default());
        // A count stored at its limit neither overflows nor stops locking.
        let worn = Attempts {
            failures: u32::MAX - 1,
            locked_until: 0,
        };
        let (_, next) = worn.attempt(0, || false);
        assert!(next.failures == u32::MAX);
    }
}
