use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Peer {
    pub account_id: String,
    pub device_id: String,
    pub fingerprint: String,
    pub key_package: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub channel: Uuid,
    pub family: Uuid,
    pub device: Uuid,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub version: u8,
    pub binding: Binding,
    pub id: Uuid,
    pub expires_at: i64,
    pub payload: Value,
}
// Persist the entire state only in SQLCipher; no Debug implementation or logging.
#[derive(Serialize, Deserialize)]
pub struct Session {
    pub binding: Binding,
    pub own: Peer,
    pub peer: Peer,
    pub(super) engine: String,
    pub(super) received: Vec<(Uuid, i64)>,
}
pub struct Enrollment {
    pub session: Session,
    pub welcome: String,
}
