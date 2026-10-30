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
}
impl From<policy::Error> for Error {
    fn from(_: policy::Error) -> Self {
        Self::Invalid
    }
}
