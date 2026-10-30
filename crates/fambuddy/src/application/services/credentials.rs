use crate::domain::Error;
use chrono::Utc;
use sha2::{Digest, Sha256};
use uuid::Uuid;
pub fn time() -> i64 {
    Utc::now().timestamp_millis()
}
pub fn secret(prefix: &str) -> String {
    format!(
        "{prefix}{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}
pub fn hash(token: &str, prefix: &str) -> Result<String, Error> {
    if !token.starts_with(prefix)
        || token.len() != prefix.len() + 64
        || !token[prefix.len()..].bytes().all(|v| v.is_ascii_hexdigit())
    {
        return Err(Error::Forbidden);
    }
    Ok(format!("{:x}", Sha256::digest(token.as_bytes())))
}
