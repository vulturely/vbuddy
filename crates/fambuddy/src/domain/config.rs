use serde::{Deserialize, Serialize};
/// Family AI runs on a parent device; the FamBuddy never holds a key or calls a provider.
pub const PARENT_DEVICE: &str = "parent_device";
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AiConfig {
    pub provider: String,
    pub model: String,
    pub endpoint: String,
    pub api_key: String,
    pub max_microusd_per_token: i64,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub destination: String,
    #[serde(default)]
    pub generation: String,
}
impl AiConfig {
    pub fn answered_on_parent_device(&self) -> bool {
        self.provider == PARENT_DEVICE
    }
}
