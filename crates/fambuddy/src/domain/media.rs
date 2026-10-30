//! Media settings are explicit and device scoped; an enabled camera is not an active capture.
use crate::domain::Error;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct MediaOptions {
    #[serde(default)]
    pub video: bool,
    #[serde(default)]
    pub ice_servers: Vec<IceServer>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IceServer {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
}
impl MediaOptions {
    pub fn validate(&self, allowed: &[String]) -> Result<(), Error> {
        if self.ice_servers.len() > 1 {
            return Err(Error::Invalid);
        }
        for server in &self.ice_servers {
            if server.urls.is_empty()
                || server.urls.len() > 4
                || server.username.len() > 160
                || server.credential.len() > 256
                || server.username.is_empty()
                || server.credential.is_empty()
            {
                return Err(Error::Invalid);
            }
            for url in &server.urls {
                if !allowed.contains(url) {
                    return Err(Error::Forbidden);
                }
            }
        }
        Ok(())
    }
}
