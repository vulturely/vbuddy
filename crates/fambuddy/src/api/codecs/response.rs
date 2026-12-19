use crate::{
    domain::{policy::Stage, Error},
    grpc as wire, protocol,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use tonic::Status;

impl From<Error> for Status {
    fn from(error: Error) -> Self {
        match error {
            Error::Forbidden => Self::permission_denied(error.to_string()),
            Error::Invalid => Self::failed_precondition(error.to_string()),
            Error::Storage => Self::unavailable(error.to_string()),
            Error::Provider => Self::failed_precondition(error.to_string()),
            Error::WrongScreenPin | Error::NoScreenPin => {
                Self::permission_denied(error.to_string())
            }
            Error::Locked => Self::resource_exhausted(error.to_string()),
            Error::InvalidLicense | Error::ExpiredLicense | Error::Unlicensed(_) => {
                Self::failed_precondition(error.to_string())
            }
            Error::Sibling | Error::NoAi(_) | Error::ProviderFailed(_) | Error::VoicesFull => {
                Self::failed_precondition(error.to_string())
            }
            Error::InvalidName => Self::invalid_argument(error.to_string()),
            Error::NameTaken => Self::already_exists(error.to_string()),
            Error::ClockNotReady => Self::unavailable(error.to_string()),
        }
    }
}
impl TryFrom<protocol::Output> for wire::GatewayOutput {
    type Error = Status;
    fn try_from(value: protocol::Output) -> Result<Self, Status> {
        Ok(Self {
            voices: value
                .voices
                .into_iter()
                .map(|voice| wire::Speaker {
                    id: voice.id.to_string(),
                    samples: voice
                        .samples
                        .into_iter()
                        .map(|values| wire::SpeakerSample { values })
                        .collect(),
                })
                .collect(),
            settings: value
                .settings
                .into_iter()
                .map(|settings| wire::DeviceSettings {
                    device: settings.device.to_string(),
                    wake_word: settings.wake_word,
                    muted: settings.muted,
                    camera_enabled: settings.camera_enabled,
                    captions_enabled: settings.captions_enabled,
                    screen_pin_set: settings.screen_pin_set,
                    auto_update: settings.updates.automatic,
                    installed_version: settings.updates.installed,
                    available_version: settings.updates.available,
                    update_state: settings.updates.state.code(),
                    update_requested: settings.updates.requested,
                    license: Some(wire::LicenseStatus {
                        state: settings.license.state.code(),
                        edition: settings.license.edition,
                        features: settings.license.features,
                        expires_at: settings
                            .license
                            .expires_at
                            .map(|at| at.to_rfc3339())
                            .unwrap_or_default(),
                        development: settings.license.development,
                    }),
                    ai_mode: settings.ai_mode.code(),
                    local_ai: settings.local_ai,
                    role: settings.role.code(),
                    name: settings.name,
                    local_ai_status: settings.local_ai_status.code(),
                    enrollment: settings.enrollment.map(|enrollment| wire::VoiceEnrollment {
                        id: enrollment.id.to_string(),
                        stage: enrollment.stage.code(),
                        message: enrollment.message,
                        expires_at: chrono::DateTime::from_timestamp(enrollment.expires_at, 0)
                            .map(|at| at.to_rfc3339())
                            .unwrap_or_default(),
                        speaker: enrollment
                            .speaker
                            .map(|id| id.to_string())
                            .unwrap_or_default(),
                    }),
                    screen: Some(wire::ScreenStatus {
                        reported: settings.screen.reported,
                        volume: settings.screen.volume.into(),
                        theme: settings.screen.theme.code(),
                        muted: settings.screen.muted,
                        request: settings.screen.request.map(|request| wire::ScreenRequest {
                            id: request.id.to_string(),
                            volume: request.volume.map(Into::into),
                            theme: request.theme.code(),
                            unmute: request.unmute,
                        }),
                    }),
                })
                .collect(),
            turns: value.turns.into_iter().map(Into::into).collect(),
            voice_labels: value
                .voice_labels
                .into_iter()
                .map(|label| wire::VoiceLabel {
                    speaker: label.speaker.to_string(),
                    name: label.name,
                    role: label.role.code(),
                })
                .collect(),
            phones: value
                .phones
                .into_iter()
                .map(|phone| wire::ParentPhone {
                    id: phone.id.to_string(),
                    paired_at: stamp(phone.paired),
                    last_seen_at: stamp(phone.seen),
                    expires_at: stamp(Some(phone.expires)),
                    current: phone.current,
                })
                .collect(),
            captions: value
                .captions
                .into_iter()
                .map(|caption| wire::Caption {
                    device: caption.device.to_string(),
                    turn: caption.turn.to_string(),
                    text: caption.text,
                    started_at: caption.started_at.to_rfc3339(),
                })
                .collect(),
            playback: value.playback.map(|playback| wire::Playback {
                turn: playback.turn.to_string(),
                text: playback.text,
                expires_at: playback.expires_at.to_rfc3339(),
            }),
            playback_allowed: value.playback_allowed,
            authorized_playback: value.authorized_playback.map(|id| id.to_string()),
            talk_offer: value.talk_offer.map(|offer| wire::TalkDescription {
                session: offer.session.to_string(),
                sdp: offer.sdp,
                video: offer.video,
                ice_servers: offer
                    .ice_servers
                    .into_iter()
                    .map(|s| wire::MediaIceServer {
                        urls: s.urls,
                        username: s.username,
                        credential: s.credential,
                    })
                    .collect(),
            }),
            talk: value.talk.map(|id| id.to_string()),
            audio: value
                .audio
                .into_iter()
                .map(|pcm| {
                    STANDARD
                        .decode(pcm)
                        .map_err(|_| Status::internal("Invalid audio state."))
                })
                .collect::<Result<_, _>>()?,
        })
    }
}
impl From<protocol::View> for wire::TurnReview {
    fn from(value: protocol::View) -> Self {
        let scope = value.scope;
        Self {
            scope: Some(wire::TurnScope {
                family: scope.family.to_string(),
                speaker: scope.speaker.to_string(),
                device: scope.device.to_string(),
                session: scope.session.to_string(),
                turn: scope.turn.to_string(),
                destination_revision: scope.destination_revision.to_string(),
            }),
            stage: stage(value.stage) as i32,
            text: value.text,
            review: value.review.map(|review| review.as_bytes().to_vec()),
            expires_at: value.expires_at.to_rfc3339(),
            destination: value.destination,
            origin: Some(wire::TurnOrigin {
                name: value.origin.name,
                role: value.origin.role.code(),
                channel: value
                    .origin
                    .channel
                    .map(|channel| channel.as_str().to_owned())
                    .unwrap_or_default(),
            }),
            answered_by: value.answered_by.code(),
            question: value.question,
            history: value
                .history
                .into_iter()
                .map(|exchange| wire::ConversationExchange {
                    question: exchange.question,
                    answer: exchange.answer,
                })
                .collect(),
        }
    }
}
fn stage(value: Stage) -> wire::TurnStage {
    match value {
        Stage::QuestionPending => wire::TurnStage::QuestionPending,
        Stage::QuestionApproved => wire::TurnStage::QuestionApproved,
        Stage::AwaitingAnswer => wire::TurnStage::AwaitingAnswer,
        Stage::AnswerPending => wire::TurnStage::AnswerPending,
        Stage::AnswerApproved => wire::TurnStage::AnswerApproved,
        Stage::PlaybackClaimed => wire::TurnStage::PlaybackClaimed,
        Stage::Cancelled => wire::TurnStage::Cancelled,
        Stage::NeedsParent => wire::TurnStage::NeedsParent,
    }
}

/// Milliseconds as a wire timestamp; empty when the hub has no record of the moment,
/// which a client shows as unknown rather than as the epoch.
fn stamp(at: Option<i64>) -> String {
    at.and_then(chrono::DateTime::from_timestamp_millis)
        .map(|at| at.to_rfc3339())
        .unwrap_or_default()
}

impl From<crate::domain::homework::Draft> for wire::HomeworkDraft {
    fn from(draft: crate::domain::homework::Draft) -> Self {
        Self {
            title: draft.title,
            questions: draft
                .questions
                .into_iter()
                .map(|question| wire::HomeworkQuestion {
                    question: question.question,
                    answer: question.answer,
                })
                .collect(),
        }
    }
}
