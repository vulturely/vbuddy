pub use crate::domain::license::{License, LicenseState};
pub use crate::domain::updates::{UpdateState, Updates};
use crate::domain::{
    actions::ReadingTask,
    asker::{AnswerSource, AskerRole, Origin},
    local_ai::AiMode,
    policy::{ReviewId, Scope, Stage},
    AiConfig,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ParentCommand {
    List {
        family: Uuid,
    },
    Configure {
        device: Uuid,
        wake_word: String,
        muted: bool,
    },
    ConfigureCamera {
        device: Uuid,
        enabled: bool,
    },
    ConfigureCaptions {
        device: Uuid,
        enabled: bool,
    },
    /// Sets the device's screen PIN; an empty PIN removes it. Only a hash is stored.
    ConfigureScreenPin {
        device: Uuid,
        pin: String,
    },
    /// Lets the device install signed updates on its own (off by default).
    ConfigureUpdates {
        device: Uuid,
        automatic: bool,
    },
    /// Installs the available update as soon as the device is idle.
    InstallUpdate {
        device: Uuid,
    },
    Approve {
        device: Uuid,
        turn: Uuid,
        review: ReviewId,
    },
    Edit {
        device: Uuid,
        turn: Uuid,
        text: String,
    },
    /// Asks the AI that wrote a pending answer for a different one.
    Revise {
        device: Uuid,
        turn: Uuid,
        instruction: String,
    },
    /// Installs a FamBuddy license from SAP for the device; an empty token removes it.
    /// The token is kept only on the hub and never returned.
    InstallLicense {
        device: Uuid,
        token: String,
    },
    /// Names an enrolled voice and says whether it is a child's or a parent's.
    LabelVoice {
        device: Uuid,
        speaker: Uuid,
        name: String,
        role: AskerRole,
    },
    /// Changes the device's screen and sound like a tap on its screen: the volume, the
    /// theme, or clearing a mute made at the screen.
    ConfigureScreen {
        device: Uuid,
        #[serde(default)]
        volume: Option<u8>,
        #[serde(default)]
        theme: crate::domain::screen::ScreenTheme,
        #[serde(default)]
        unmute: bool,
    },
    /// Forgets a voice enrolled on the device and mutes listening, so the device reloads
    /// its voices before it listens again.
    RemoveVoice {
        device: Uuid,
        speaker: Uuid,
    },
    /// Enrolls a new voice on the device now, with this label; listening is muted.
    EnrollVoice {
        device: Uuid,
        name: String,
        role: AskerRole,
    },
    /// The parent's name for the Buddy, unique in the family whatever the case.
    Rename {
        device: Uuid,
        name: String,
    },
    /// How the device answers a parent's questions; unspecified returns to the default.
    ConfigureAiMode {
        device: Uuid,
        mode: AiMode,
    },
    /// Sends a question that waits for a parent, after the on-device AI could not answer
    /// it, to the provider configured for the device.
    AskCloud {
        device: Uuid,
        turn: Uuid,
    },
    /// An answer a parent device produced with family AI for an approved question.
    Answer {
        device: Uuid,
        turn: Uuid,
        text: String,
    },
    Cancel {
        device: Uuid,
        turn: Uuid,
    },
    Announce {
        device: Uuid,
        text: String,
    },
    /// A parent's own question for the device's AI; asking it approves it.
    Ask {
        device: Uuid,
        text: String,
    },
    SaveProvider {
        device: Uuid,
        config: AiConfig,
    },
    Revoke {
        device: Uuid,
    },
    StartTalk {
        device: Uuid,
    },
    Talk {
        device: Uuid,
        session: Uuid,
        pcm: Option<String>,
    },
    StopTalk {
        device: Uuid,
        session: Uuid,
    },
    Logout {},
    /// The family's live phone sessions, for a parent choosing one to revoke.
    ListPhones {},
    /// Ends one phone's session, the lost-phone remedy that leaves the rest of the
    /// family signed in. A parent may end their own session this way too; it is the
    /// same as a logout.
    RevokePhone {
        phone: Uuid,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DeviceCommand {
    TalkAnswer {
        session: Uuid,
        sdp: String,
    },
    Voices {},
    Submit {
        speaker: Uuid,
        turn: Uuid,
        session: Uuid,
        text: String,
    },
    /// A request about a page held up to the camera ("read this", "help me with this"),
    /// with the text the device read from it (`SubmitQuestion.reading`).
    Read {
        speaker: Uuid,
        turn: Uuid,
        session: Uuid,
        text: String,
        task: ReadingTask,
        page: String,
    },
    Poll {},
    PlaybackStatus {
        turn: Uuid,
    },
    Complete {
        turn: Uuid,
    },
    Talk {
        session: Uuid,
        pcm: Option<String>,
    },
    /// Checks a PIN entered on the device's own screen.
    VerifyScreenPin {
        pin: String,
    },
    /// What the device's updater last saw.
    ReportVersions {
        installed: String,
        available: String,
        state: UpdateState,
    },
    /// The device is recording a parent's enrollment request, or could not.
    ReportEnrollment {
        id: Uuid,
        stage: crate::domain::enrollment::Stage,
        message: String,
    },
    /// The speaker vectors recorded for a parent's enrollment request.
    SubmitEnrollment {
        id: Uuid,
        samples: Vec<Vec<f64>>,
    },
    /// The device's screen now; `request` is the parent's change it just applied.
    ReportScreen {
        request: Option<Uuid>,
        volume: u8,
        theme: crate::domain::screen::ScreenTheme,
        muted: bool,
    },
    /// What the device said for a basic action it did without AI; shown to parents as
    /// a caption, never stored.
    ActionSpoken {
        text: String,
    },
}
#[derive(Serialize, Deserialize)]
pub struct Settings {
    pub device: Uuid,
    pub wake_word: String,
    pub muted: bool,
    #[serde(default)]
    pub camera_enabled: bool,
    #[serde(default = "shown_by_default")]
    pub captions_enabled: bool,
    #[serde(default)]
    pub screen_pin_set: bool,
    #[serde(default)]
    pub updates: Updates,
    /// What the device's license allows now; never the token.
    #[serde(default)]
    pub license: License,
    /// The AI mode in effect: the parent's choice, else the default.
    #[serde(default)]
    pub ai_mode: AiMode,
    /// On-device AI can answer now: allowed by the hardware, licensed and running.
    #[serde(default)]
    pub local_ai: bool,
    /// The screen and sound as the device last reported them, and a parent's change.
    #[serde(default)]
    pub screen: crate::domain::screen::Screen,
    /// A Buddy or a headless Sibling, as the hub was installed.
    #[serde(default)]
    pub role: crate::domain::buddy::Role,
    /// The parent's name for the Buddy; empty until one is given.
    #[serde(default)]
    pub name: String,
    /// Why on-device AI can or cannot answer now; `local_ai` is true only when ready.
    #[serde(default)]
    pub local_ai_status: crate::domain::ai_status::LocalStatus,
    /// A parent's latest request to enroll a voice, as of now.
    #[serde(default)]
    pub enrollment: Option<crate::domain::enrollment::Enrollment>,
}
/// Captions are on unless a parent turns them off.
fn shown_by_default() -> bool {
    true
}
#[derive(Serialize, Deserialize)]
pub struct View {
    pub scope: Scope,
    pub stage: Stage,
    pub text: String,
    pub review: Option<ReviewId>,
    pub expires_at: DateTime<Utc>,
    pub destination: String,
    #[serde(default)]
    pub origin: Origin,
    #[serde(default)]
    pub answered_by: AnswerSource,
    /// The question an answer replies to; empty for a question still under review (its
    /// `text` is the question), a fixed reply and an announcement.
    #[serde(default)]
    pub question: String,
    /// The conversation's earlier exchanges, oldest first, only on a question waiting for
    /// a parent device's AI, which answers it with them (`domain::conversation`).
    #[serde(default)]
    pub history: Vec<crate::domain::conversation::Exchange>,
}
#[derive(Serialize, Deserialize, Default)]
pub struct Output {
    pub voices: Vec<Speaker>,
    pub settings: Vec<Settings>,
    pub turns: Vec<View>,
    pub playback: Option<Playback>,
    pub playback_allowed: bool,
    pub authorized_playback: Option<Uuid>,
    pub talk: Option<Uuid>,
    pub audio: Vec<String>,
    pub talk_offer: Option<TalkDescription>,
    pub captions: Vec<Caption>,
    /// Parents only: every enrolled voice on their devices and who it belongs to.
    #[serde(default)]
    pub voice_labels: Vec<VoiceLabel>,
    /// Parents only, for `ParentCommand::ListPhones`: the family's live phone sessions.
    #[serde(default)]
    pub phones: Vec<Phone>,
}
/// A live phone session of the family. An away-from-home endpoint grant is not a session
/// and is never listed as one.
#[derive(Clone, Serialize, Deserialize)]
pub struct Phone {
    pub id: Uuid,
    /// Milliseconds; `None` for a session paired before the hub recorded the time.
    pub paired: Option<i64>,
    /// When the session was last renewed, which is when the app was last used, accurate
    /// to a renewal interval. `None` for a session paired before the hub recorded it.
    pub seen: Option<i64>,
    /// When the session lapses if the app is not used again.
    pub expires: i64,
    /// Whether this is the session that asked, so a parent can tell their own phone from
    /// the one they mean to revoke.
    pub current: bool,
}
/// An enrolled voice and its label; an unlabelled voice has no name and no role.
#[derive(Clone, Serialize, Deserialize)]
pub struct VoiceLabel {
    pub device: Uuid,
    pub speaker: Uuid,
    pub name: String,
    pub role: AskerRole,
}
/// What a device is saying now. Live state only; captions are never stored.
#[derive(Clone, Serialize, Deserialize)]
pub struct Caption {
    pub device: Uuid,
    pub turn: Uuid,
    pub text: String,
    pub started_at: DateTime<Utc>,
}
#[derive(Serialize, Deserialize)]
pub struct Playback {
    pub turn: Uuid,
    pub text: String,
    pub expires_at: DateTime<Utc>,
}
#[derive(Serialize, Deserialize)]
pub struct PairedPhone {
    pub token: String,
    pub family: Uuid,
    pub expires_at: DateTime<Utc>,
}
#[derive(Serialize, Deserialize)]
pub struct Speaker {
    pub id: Uuid,
    pub samples: Vec<Vec<f64>>,
}

#[cfg(feature = "application")]
impl ParentCommand {
    pub(crate) fn device_id(&self) -> Option<Uuid> {
        match self {
            Self::ConfigureCamera { device, .. }
            | Self::ConfigureCaptions { device, .. }
            | Self::ConfigureScreenPin { device, .. }
            | Self::ConfigureUpdates { device, .. }
            | Self::InstallUpdate { device }
            | Self::Configure { device, .. }
            | Self::Approve { device, .. }
            | Self::Edit { device, .. }
            | Self::Revise { device, .. }
            | Self::LabelVoice { device, .. }
            | Self::RemoveVoice { device, .. }
            | Self::Rename { device, .. }
            | Self::EnrollVoice { device, .. }
            | Self::ConfigureScreen { device, .. }
            | Self::InstallLicense { device, .. }
            | Self::ConfigureAiMode { device, .. }
            | Self::AskCloud { device, .. }
            | Self::Answer { device, .. }
            | Self::Cancel { device, .. }
            | Self::Announce { device, .. }
            | Self::Ask { device, .. }
            | Self::SaveProvider { device, .. }
            | Self::Revoke { device }
            | Self::StartTalk { device }
            | Self::Talk { device, .. }
            | Self::StopTalk { device, .. } => Some(*device),
            Self::List { .. }
            | Self::Logout {}
            | Self::ListPhones {}
            | Self::RevokePhone { .. } => None,
        }
    }

    /// Commands that need the Buddy's agent, microphone, speaker, camera or screen, which
    /// a headless Sibling does not have. Licenses, AI settings, names and revoking work
    /// on every Buddy.
    pub(crate) const fn needs_agent(&self) -> bool {
        !matches!(
            self,
            Self::List { .. }
                | Self::Logout {}
                | Self::ListPhones {}
                | Self::RevokePhone { .. }
                | Self::InstallLicense { .. }
                | Self::ConfigureAiMode { .. }
                | Self::SaveProvider { .. }
                | Self::Rename { .. }
                | Self::Revoke { .. }
        )
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TalkDescription {
    pub session: Uuid,
    pub sdp: String,
    #[serde(default)]
    pub video: bool,
    #[serde(default)]
    pub ice_servers: Vec<crate::domain::media::IceServer>,
}
