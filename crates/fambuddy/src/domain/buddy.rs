//! What kind of Buddy this hub is, and the name a parent gives a Buddy
//! (docs/buddy-mesh.md). A Sibling is a headless Buddy: the hub and its on-device AI
//! with no microphone, speaker, camera or screen.
use super::Error;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The voice robot, with its agent, microphone and speaker.
    #[default]
    Buddy,
    /// A headless Buddy: skills only.
    Sibling,
}
impl Role {
    /// The wire number, matching `BuddyRole` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::Buddy => 1,
            Self::Sibling => 2,
        }
    }
    /// The installer's `FAMBUDDY_ROLE`; unset is a Buddy. Anything unknown is refused, so
    /// a mistyped role never starts a hub that accepts voice commands it should not.
    pub fn from_setting(value: Option<&str>) -> Result<Self, Error> {
        match value.map(str::trim) {
            None | Some("" | "buddy") => Ok(Self::Buddy),
            Some("sibling") => Ok(Self::Sibling),
            Some(_) => Err(Error::Invalid),
        }
    }
}

/// The longest name, in characters.
pub const MAX_NAME: usize = 40;

/// A parent's name for a Buddy: trimmed, 1 to 40 characters, no control characters.
/// It is display text only and never goes into a prompt or a command.
pub fn name(value: &str) -> Result<String, Error> {
    let name = value.trim();
    let length = name.chars().count();
    if length == 0 || length > MAX_NAME || name.chars().any(char::is_control) {
        return Err(Error::InvalidName);
    }
    Ok(name.to_owned())
}

/// Whether two names are the same name to a person: case and surrounding space aside.
pub fn same_name(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}
