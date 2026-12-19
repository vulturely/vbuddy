//! Whether a time source has corrected this device's wall clock.
//!
//! A Pi whose RTC has no battery boots at the epoch; systemd then raises the
//! clock to a stale last-known value, and the hub can start before any time
//! source has corrected it. A setup code carries an absolute `expires_at`, so
//! one minted in that window is rejected by the parent app the instant the
//! clock jumps forward - the code looks hours expired.

/// Reports whether a time source has corrected the wall clock.
pub trait ClockSync: Send + Sync {
    /// `false` only when the platform can show the clock is still uncorrected.
    ///
    /// "Unknown" must read as corrected. A host whose time is managed by
    /// something we cannot inspect has to stay able to pair, so an adapter
    /// returns `true` whenever it cannot prove otherwise.
    fn synchronized(&self) -> bool;
}

/// The default for hosts with no inspectable time source, and for tests.
///
/// Composition wires a platform adapter over this; see
/// `storage::files::clock::SystemdClockSync`.
pub struct AssumeSynchronized;

impl ClockSync for AssumeSynchronized {
    fn synchronized(&self) -> bool {
        true
    }
}
