#[cfg(all(test, any(feature = "server", feature = "remote-relay")))]
pub use crate::application::credentials::secret;
pub use crate::application::credentials::{hash, time};
use crate::domain::Error;
use uuid::Uuid;
pub(super) fn uuid(value: String) -> Result<Uuid, Error> {
    Uuid::parse_str(&value).map_err(|_| Error::Storage)
}
