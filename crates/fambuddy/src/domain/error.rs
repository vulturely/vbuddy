use super::policy;
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Paired parent or device access required.")]
    Forbidden,
    #[error("Request is invalid, stale, muted or expired.")]
    Invalid,
    #[error("Encrypted FamBuddy storage unavailable.")]
    Storage,
    #[error("AI provider unavailable. No request will be retried automatically.")]
    Provider,
    #[error("That screen PIN is not right.")]
    WrongScreenPin,
    #[error("No screen PIN is set. A parent can set one in the FamBuddy app.")]
    NoScreenPin,
    #[error("Too many wrong screen PINs. Try again in a few minutes.")]
    Locked,
    #[error(
        "That is not a valid FamBuddy license. Copy the whole license from Swavan and try again."
    )]
    InvalidLicense,
    #[error("That FamBuddy license has expired. Renew it in Swavan, then install the new one.")]
    ExpiredLicense,
    #[error("This needs a FamBuddy license with {}.", .0.label())]
    Unlicensed(super::license::Feature),
    /// No allowed AI could answer; says why and what a parent can change.
    #[error("{0}")]
    NoAi(super::ai_status::NoAi),
    /// The AI provider failed in a way a parent can act on.
    #[error("{0}")]
    ProviderFailed(super::ai_status::ProviderFailure),
    #[error("This FamBuddy already has 8 voices. Remove one before adding another.")]
    VoicesFull,
    #[error("A Sibling has no microphone, speaker, camera or screen.")]
    Sibling,
    #[error("Give the Buddy a name of 1 to 40 characters.")]
    InvalidName,
    #[error("Another Buddy in the family already has that name.")]
    NameTaken,
    /// The clock has not been corrected yet, so an absolute expiry cannot be trusted.
    #[error(
        "The FamBuddy is still setting its clock. Wait a moment, then create the setup code again."
    )]
    ClockNotReady,
}
impl From<policy::Error> for Error {
    fn from(_: policy::Error) -> Self {
        Self::Invalid
    }
}
