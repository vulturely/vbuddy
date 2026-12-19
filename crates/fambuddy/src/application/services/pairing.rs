//! Minting one-use setup codes, shared by the administrator's CLI and the Buddy's screen.
//!
//! Both entry points mint inside a transaction the caller already owns. That is not a
//! style preference: a screen request is served while the hub's repository lock is held,
//! so a mint that opened its own transaction would deadlock, and an authorization check
//! that committed separately from its own write would break the one-transaction rule.
use super::{
    admin_store::PairingCode,
    credentials::{hash, secret, time},
    repository::Transaction,
};
use crate::domain::Error;

/// How long a home-network pairing code lasts. It is redeemed by a parent standing at
/// the Buddy, and its expiry never leaves the device.
pub const PHONE_LIFETIME_MS: i64 = 120_000;

/// A minted code and when it stops working, so no caller has to re-parse a code to find
/// out.
pub struct Minted {
    pub code: String,
    pub expires_at: i64,
}

/// Mints a home-network pairing code for the active family and records its hash.
///
/// Only the hash is stored (`pairings.token_hash`), so the code itself exists in one
/// place: the reply travelling to whoever asked for it.
pub fn mint_phone_pairing(transaction: &dyn Transaction) -> Result<Minted, Error> {
    let family = transaction.active_family()?;
    let code = secret("vfp_");
    let expires_at = time() + PHONE_LIFETIME_MS;
    transaction.save_pairing(&PairingCode {
        family,
        token_hash: hash(&code, "vfp_")?,
        expires: expires_at,
    })?;
    Ok(Minted { code, expires_at })
}

/// Mints a relay bootstrap code bound to `device` and records it.
///
/// The invitation row keeps the whole code because the device has to decrypt the
/// parent's sealed request with it later. `save_invitation` removes any earlier
/// unconsumed invitation for the same device first, so asking again invalidates the
/// previous code instead of leaving two live secrets.
#[cfg(feature = "remote-relay")]
pub fn mint_relay_invitation(
    transaction: &dyn Transaction,
    device: uuid::Uuid,
) -> Result<Minted, Error> {
    let invite = vulture_chat_crypto::bootstrap::Invite::generate(&device.to_string(), time())
        .map_err(|_| Error::Invalid)?;
    let code = invite.code().map_err(|_| Error::Invalid)?;
    transaction.prune_setups()?;
    transaction.save_invitation(&super::onboarding_store::NewInvitation {
        id: invite.id,
        device,
        code: code.clone(),
        expires: invite.expires_at,
    })?;
    Ok(Minted {
        code,
        expires_at: invite.expires_at,
    })
}

impl super::Hub {
    /// Mints a one-use setup code for a parent standing at the Buddy's screen, after the
    /// screen PIN.
    ///
    /// The PIN is a presence gate, not the setup authentication: it decides who may
    /// cause a mint at the device, backed by the existing lockout. What authenticates the
    /// setup is the high-entropy code itself.
    ///
    /// Everything happens in one transaction — authentication, the license check, the PIN
    /// check and its counted failure, the mute, and the mint — so no code can exist
    /// without the checks that allowed it.
    pub async fn screen_setup_code(
        &self,
        token: &str,
        pin: &str,
        scope: crate::domain::pairing::SetupScope,
    ) -> Result<Minted, Error> {
        use crate::domain::pairing::SetupScope;
        // A relay code carries an absolute expiry that the parent's clock judges with no
        // tolerance, so an uncorrected clock mints a code nobody can redeem. Checked
        // before the license, because license validity is judged against this same clock.
        #[cfg(feature = "remote-relay")]
        if scope == SetupScope::Relay && !self.clock.synchronized() {
            return Err(Error::ClockNotReady);
        }
        let mut repository = self.repository.lock().await;
        let transaction = repository.begin()?;
        let device = self.licensed_device(transaction.authenticate_device(token)?);
        // A Sibling is headless, so nobody can be standing at its screen.
        self.require_buddy()?;
        transaction.prune()?;
        if let Err(error) = super::device::verify_screen_pin(transaction.as_ref(), &device, pin) {
            // Keep the counted failure, or the lock, even though the request is refused.
            transaction.commit()?;
            return Err(error);
        }
        let minted = match scope {
            SetupScope::Lan => mint_phone_pairing(transaction.as_ref())?,
            #[cfg(feature = "remote-relay")]
            SetupScope::Relay => {
                self.require(&device, crate::domain::license::Feature::RemoteAccess)?;
                // A relay enrollment is only accepted while the device is muted, and a
                // Buddy being handed to a parent should be quiet anyway. Muting here, in
                // the same transaction, means a relay code never exists without the mute
                // that lets it be redeemed.
                self.mute_listening(transaction.as_ref(), &device)?;
                mint_relay_invitation(transaction.as_ref(), device.id)?
            }
            #[cfg(not(feature = "remote-relay"))]
            SetupScope::Relay => return Err(Error::Invalid),
        };
        transaction.commit()?;
        self.changed();
        Ok(minted)
    }
}
