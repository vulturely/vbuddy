//! Why no AI could answer, in words a parent can act on: the on-device AI's readiness, the
//! AI mode and the provider, and what went wrong at the provider.
use super::local_ai::AiMode;
use serde::{Deserialize, Serialize};

/// Whether the FamBuddy's own model can answer now, and if not, why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalStatus {
    /// No on-device AI here: the hardware cannot run it, or it was not installed.
    #[default]
    None,
    /// Installed, but the license does not include On-device AI.
    Unlicensed,
    /// Installed and licensed; the model is not answering yet (starting, or stopped).
    Starting,
    Ready,
}
impl LocalStatus {
    /// The wire number, matching `LocalAiStatus` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::None => 1,
            Self::Unlicensed => 2,
            Self::Starting => 3,
            Self::Ready => 4,
        }
    }
}

/// A parent's request no allowed AI could answer, with what each AI lacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoAi {
    pub local: LocalStatus,
    /// The device's stored mode; unspecified means the default.
    pub mode: AiMode,
    /// A provider is configured for the device.
    pub cloud: bool,
}
impl std::fmt::Display for NoAi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mode = self.mode.effective(self.cloud);
        // Cloud only never asks the on-device AI, so its state is not the reason.
        let local = match (mode, self.local) {
            (AiMode::CloudOnly, _) => None,
            (_, LocalStatus::None) => Some("this FamBuddy has no on-device AI"),
            (_, LocalStatus::Unlicensed) => {
                Some("its on-device AI needs a FamBuddy license with On-device AI")
            }
            (_, LocalStatus::Starting) => Some("its on-device AI is not running yet"),
            (_, LocalStatus::Ready) => Some("its on-device AI could not answer it"),
        };
        let cloud = if !self.cloud {
            "no AI provider is set up"
        } else if mode == AiMode::LocalOnly {
            "its AI mode is Local only"
        } else {
            "its AI provider is not available"
        };
        let hint = match (self.cloud, mode, self.local) {
            (false, _, LocalStatus::Unlicensed) => {
                "Install a license with On-device AI, or choose an AI provider."
            }
            (false, _, _) => "Choose an AI provider for this FamBuddy.",
            (true, AiMode::LocalOnly, _) => {
                "Change the AI mode to Local first to let its AI provider answer."
            }
            (true, _, LocalStatus::Starting) => "Try again in a minute.",
            (true, _, _) => "Try again later.",
        };
        match local {
            Some(local) => write!(f, "No AI could answer this: {local}, and {cloud}. {hint}"),
            None => write!(f, "No AI could answer this: {cloud}. {hint}"),
        }
    }
}

/// What went wrong at the AI provider, when a parent can do something about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderFailure {
    /// 401 or 403: the key is wrong, revoked or lacks access to the model.
    KeyRefused,
    /// 400 or 404: usually a model name the provider does not know.
    Refused(u16),
    /// 429: too many requests, or no credit left.
    Limited,
    /// 5xx: the provider's own problem.
    Down(u16),
    /// No answer within the time limit.
    Timeout,
    /// The provider could not be reached at all.
    Unreachable,
}
impl ProviderFailure {
    /// The failure for an HTTP status the provider returned; `None` for anything else.
    pub fn from_status(status: u16) -> Option<Self> {
        match status {
            401 | 403 => Some(Self::KeyRefused),
            400 | 404 => Some(Self::Refused(status)),
            429 => Some(Self::Limited),
            500..=599 => Some(Self::Down(status)),
            _ => None,
        }
    }
}
impl std::fmt::Display for ProviderFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::KeyRefused => f.write_str(
                "The AI provider refused the API key. Check the key and model in this FamBuddy's AI provider settings.",
            ),
            Self::Refused(status) => write!(
                f,
                "The AI provider refused the request (HTTP {status}). Check the model name in this FamBuddy's AI provider settings."
            ),
            Self::Limited => f.write_str(
                "The AI provider is limiting requests or the account is out of credit. Try again later.",
            ),
            Self::Down(status) => write!(
                f,
                "The AI provider had a problem (HTTP {status}). Try again later."
            ),
            Self::Timeout => f.write_str("The AI provider took too long to answer. Try again."),
            Self::Unreachable => f.write_str(
                "The FamBuddy could not reach the AI provider. Check its internet connection.",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(local: LocalStatus, mode: AiMode, cloud: bool) -> String {
        NoAi { local, mode, cloud }.to_string()
    }

    #[test]
    fn says_what_each_ai_lacked_and_what_to_change() {
        use AiMode::*;
        use LocalStatus::*;
        assert_eq!(
            said(None, Unspecified, false),
            "No AI could answer this: this FamBuddy has no on-device AI, and no AI provider is set up. Choose an AI provider for this FamBuddy."
        );
        assert_eq!(
            said(Unlicensed, Unspecified, false),
            "No AI could answer this: its on-device AI needs a FamBuddy license with On-device AI, and no AI provider is set up. Install a license with On-device AI, or choose an AI provider."
        );
        assert_eq!(
            said(Starting, LocalOnly, true),
            "No AI could answer this: its on-device AI is not running yet, and its AI mode is Local only. Change the AI mode to Local first to let its AI provider answer."
        );
        assert_eq!(
            said(Ready, LocalFirst, true),
            "No AI could answer this: its on-device AI could not answer it, and its AI provider is not available. Try again later."
        );
        assert_eq!(
            said(Starting, LocalFirst, true),
            "No AI could answer this: its on-device AI is not running yet, and its AI provider is not available. Try again in a minute."
        );
        // Cloud only never asks the on-device AI, so it is not mentioned.
        assert_eq!(
            said(Ready, CloudOnly, false),
            "No AI could answer this: no AI provider is set up. Choose an AI provider for this FamBuddy."
        );
        assert_eq!(
            (
                None.code(),
                Unlicensed.code(),
                Starting.code(),
                Ready.code()
            ),
            (1, 2, 3, 4)
        );
    }

    #[test]
    fn provider_failures_name_the_cause_and_never_the_response_body() {
        use ProviderFailure::*;
        for (status, failure) in [
            (401, Some(KeyRefused)),
            (403, Some(KeyRefused)),
            (400, Some(Refused(400))),
            (404, Some(Refused(404))),
            (429, Some(Limited)),
            (500, Some(Down(500))),
            (503, Some(Down(503))),
            (302, Option::None),
            (418, Option::None),
        ] {
            assert_eq!(ProviderFailure::from_status(status), failure, "{status}");
        }
        assert!(KeyRefused.to_string().contains("refused the API key"));
        assert!(Refused(404).to_string().contains("HTTP 404"));
        assert!(Limited.to_string().contains("out of credit"));
        assert!(Down(503).to_string().contains("HTTP 503"));
        assert!(Timeout.to_string().contains("took too long"));
        assert!(Unreachable.to_string().contains("could not reach"));
    }
}
