//! Who asked a question and who answered it. Parents label enrolled voices; an
//! unlabelled voice is treated as a child's.
use super::Error;
use serde::{Deserialize, Serialize};

/// The longest name a parent may give a voice, in characters.
const MAX_NAME_CHARS: usize = 40;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskerRole {
    /// Not known; treated as a child.
    #[default]
    Unspecified,
    Child,
    Parent,
}
impl AskerRole {
    /// The stored and wire number, matching `AskerRole` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::Child => 1,
            Self::Parent => 2,
        }
    }
    /// Unknown numbers read as unspecified, which is treated as a child.
    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Self::Child,
            2 => Self::Parent,
            _ => Self::Unspecified,
        }
    }
}

/// A parent's name for an enrolled voice and whose voice it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceLabel {
    pub name: String,
    pub role: AskerRole,
}
impl VoiceLabel {
    /// 1 to 40 characters once trimmed, no control characters, and a child or parent role.
    pub fn new(name: &str, role: AskerRole) -> Result<Self, Error> {
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > MAX_NAME_CHARS
            || name.chars().any(char::is_control)
            || role == AskerRole::Unspecified
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            name: name.into(),
            role,
        })
    }
}

/// How a request reached the hub.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskChannel {
    /// Asked aloud on the FamBuddy.
    Voice,
    /// A parent's own question from the parent app.
    App,
}
impl AskChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::App => "app",
        }
    }
}

/// Where a request came from. Turns stored before origins were recorded read as unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    pub name: String,
    pub role: AskerRole,
    pub channel: Option<AskChannel>,
}
impl Origin {
    /// A spoken question: the voice's label, or an unnamed child when it has none.
    pub fn voice(label: Option<VoiceLabel>) -> Self {
        let (name, role) = label.map_or((String::new(), AskerRole::Child), |label| {
            (label.name, label.role)
        });
        Self {
            name,
            role,
            channel: Some(AskChannel::Voice),
        }
    }
    /// A parent's own question from the app. The hub does not know parents' names.
    pub fn parent_app() -> Self {
        Self {
            name: String::new(),
            role: AskerRole::Parent,
            channel: Some(AskChannel::App),
        }
    }
}

/// Who wrote the answer a parent is reviewing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnswerSource {
    #[default]
    Unspecified,
    /// The FamBuddy's configured AI provider.
    Provider,
    /// Family AI on the approving parent's device.
    ParentDevice,
    /// The FamBuddy's own on-device model.
    Local,
    /// The configured provider, used for this turn because a parent chose it.
    Cloud,
    /// A parent typed or edited the answer.
    Parent,
}
impl AnswerSource {
    /// The wire number, matching `AnswerSource` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::Provider => 1,
            Self::ParentDevice => 2,
            Self::Local => 3,
            Self::Cloud => 4,
            Self::Parent => 5,
        }
    }

    /// An AI away from the device wrote it, so the question was sent there.
    pub fn is_away(self) -> bool {
        matches!(self, Self::Provider | Self::ParentDevice | Self::Cloud)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_trimmed_bounded_printable_and_name_a_child_or_parent() {
        let label = VoiceLabel::new("  Maya ", AskerRole::Child).unwrap();
        assert_eq!(label.name, "Maya");
        assert_eq!(label.role, AskerRole::Child);
        assert!(VoiceLabel::new(&"é".repeat(40), AskerRole::Parent).is_ok());
        for (name, role) in [
            ("", AskerRole::Child),
            ("   ", AskerRole::Child),
            (&*"a".repeat(41), AskerRole::Child),
            ("Ma\u{7}ya", AskerRole::Child),
            ("Ma\nya", AskerRole::Parent),
            ("Maya", AskerRole::Unspecified),
        ] {
            assert!(matches!(VoiceLabel::new(name, role), Err(Error::Invalid)));
        }
    }

    #[test]
    fn roles_round_trip_and_unknown_numbers_read_as_unspecified() {
        for role in [AskerRole::Unspecified, AskerRole::Child, AskerRole::Parent] {
            assert_eq!(AskerRole::from_code(role.code()), role);
        }
        assert_eq!(AskerRole::from_code(9), AskerRole::Unspecified);
        assert_eq!(AskerRole::from_code(-1), AskerRole::Unspecified);
    }

    #[test]
    fn unlabelled_voices_are_children_and_app_questions_are_a_parent_s() {
        let child = Origin::voice(None);
        assert_eq!(
            (child.name.as_str(), child.role, child.channel),
            ("", AskerRole::Child, Some(AskChannel::Voice))
        );
        let labelled = Origin::voice(Some(VoiceLabel::new("Dad", AskerRole::Parent).unwrap()));
        assert_eq!(
            (labelled.name.as_str(), labelled.role),
            ("Dad", AskerRole::Parent)
        );
        let app = Origin::parent_app();
        assert_eq!(
            (
                app.name.as_str(),
                app.role,
                app.channel.map(AskChannel::as_str)
            ),
            ("", AskerRole::Parent, Some("app"))
        );
        assert_eq!(AskChannel::Voice.as_str(), "voice");
        let unknown: Origin = serde_json::from_str("{}").unwrap();
        assert_eq!(unknown, Origin::default());
    }

    #[test]
    fn answer_sources_use_the_contract_numbers() {
        assert_eq!(
            [
                AnswerSource::Unspecified,
                AnswerSource::Provider,
                AnswerSource::ParentDevice,
                AnswerSource::Local,
                AnswerSource::Cloud,
                AnswerSource::Parent
            ]
            .map(AnswerSource::code),
            [0, 1, 2, 3, 4, 5]
        );
    }
}
