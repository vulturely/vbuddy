//! How a one-use setup code will be redeemed.

/// Which code a parent asked the Buddy's screen for.
///
/// The two are not interchangeable: a home-network code is redeemed against this hub
/// directly and its expiry never leaves the device, while a relay code carries an
/// absolute expiry across the trust boundary and needs a license and a corrected clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SetupScope {
    /// Redeemed by `PairPhone` on the home network.
    #[default]
    Lan,
    /// Redeemed through the family server, on or off the home network.
    Relay,
}
