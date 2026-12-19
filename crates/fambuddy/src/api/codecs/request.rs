use crate::{
    domain::{policy::ReviewId, AiConfig},
    grpc as wire, protocol,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use tonic::Status;
use uuid::Uuid;

fn id(value: &str) -> Result<Uuid, Status> {
    Uuid::parse_str(value)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or_else(|| Status::invalid_argument("A nonzero UUID is required."))
}
/// Who asked aloud: an enrolled voice, or empty for a voice the device could not tell
/// apart, kept as the nil UUID so the hub treats it as a child's.
fn speaker(value: &str) -> Result<Uuid, Status> {
    if value.is_empty() {
        Ok(Uuid::nil())
    } else {
        id(value)
    }
}
fn pcm(bytes: Option<Vec<u8>>) -> Result<Option<String>, Status> {
    bytes
        .map(|bytes| {
            if bytes.is_empty() || bytes.len() > 4096 || bytes.len() % 2 != 0 {
                return Err(Status::invalid_argument("Invalid PCM frame."));
            }
            Ok(STANDARD.encode(bytes))
        })
        .transpose()
}

impl TryFrom<wire::ParentCommandRequest> for protocol::ParentCommand {
    type Error = Status;
    fn try_from(request: wire::ParentCommandRequest) -> Result<Self, Status> {
        use wire::parent_command_request::Command;
        let command = request
            .command
            .ok_or_else(|| Status::invalid_argument("Command required."))?;
        Ok(match command {
            Command::List(value) => Self::List {
                family: id(&value.family)?,
            },
            Command::Configure(value) => Self::Configure {
                device: id(&value.device)?,
                wake_word: value.wake_word,
                muted: value.muted,
            },
            Command::Approve(value) => Self::Approve {
                device: id(&value.device)?,
                turn: id(&value.turn)?,
                review: ReviewId::from_bytes(&value.review)
                    .map_err(|_| Status::invalid_argument("Invalid review digest."))?,
            },
            Command::Edit(value) => Self::Edit {
                device: id(&value.device)?,
                turn: id(&value.turn)?,
                text: value.text,
            },
            Command::Revise(value) => Self::Revise {
                device: id(&value.device)?,
                turn: id(&value.turn)?,
                instruction: value.instruction,
            },
            Command::LabelVoice(value) => Self::LabelVoice {
                device: id(&value.device)?,
                speaker: id(&value.speaker)?,
                name: value.name,
                role: crate::domain::asker::AskerRole::from_code(value.role),
            },
            Command::ConfigureScreen(value) => Self::ConfigureScreen {
                device: id(&value.device)?,
                volume: value
                    .volume
                    .map(|level| u8::try_from(level).ok().filter(|level| *level <= 100))
                    .map(|level| {
                        level.ok_or_else(|| Status::invalid_argument("Volume is 0 to 100."))
                    })
                    .transpose()?,
                theme: crate::domain::screen::ScreenTheme::from_code(value.theme),
                unmute: value.unmute,
            },
            Command::EnrollVoice(value) => Self::EnrollVoice {
                device: id(&value.device)?,
                name: value.name,
                role: crate::domain::asker::AskerRole::from_code(value.role),
            },
            Command::Rename(value) => Self::Rename {
                device: id(&value.device)?,
                name: value.name,
            },
            Command::RemoveVoice(value) => Self::RemoveVoice {
                device: id(&value.device)?,
                speaker: id(&value.speaker)?,
            },
            Command::InstallLicense(value) => Self::InstallLicense {
                device: id(&value.device)?,
                token: value.token,
            },
            Command::ConfigureAiMode(value) => Self::ConfigureAiMode {
                device: id(&value.device)?,
                mode: crate::domain::local_ai::AiMode::from_code(value.mode),
            },
            Command::AskCloud(value) => Self::AskCloud {
                device: id(&value.device)?,
                turn: id(&value.turn)?,
            },
            Command::Answer(value) => Self::Answer {
                device: id(&value.device)?,
                turn: id(&value.turn)?,
                text: value.text,
            },
            Command::Cancel(value) => Self::Cancel {
                device: id(&value.device)?,
                turn: id(&value.turn)?,
            },
            Command::Announce(value) => Self::Announce {
                device: id(&value.device)?,
                text: value.text,
            },
            Command::SaveProvider(value) => Self::SaveProvider {
                device: id(&value.device)?,
                config: value
                    .config
                    .ok_or_else(|| Status::invalid_argument("Provider required."))?
                    .into(),
            },
            Command::Revoke(value) => Self::Revoke {
                device: id(&value.device)?,
            },
            Command::StartTalk(value) => Self::StartTalk {
                device: id(&value.device)?,
            },
            Command::Talk(value) => Self::Talk {
                device: id(&value.device)?,
                session: id(&value.session)?,
                pcm: pcm(value.pcm)?,
            },
            Command::StopTalk(value) => Self::StopTalk {
                device: id(&value.device)?,
                session: id(&value.session)?,
            },
            Command::ConfigureCamera(value) => Self::ConfigureCamera {
                device: id(&value.device)?,
                enabled: value.enabled,
            },
            Command::ConfigureCaptions(value) => Self::ConfigureCaptions {
                device: id(&value.device)?,
                enabled: value.enabled,
            },
            Command::ConfigureScreenPin(value) => Self::ConfigureScreenPin {
                device: id(&value.device)?,
                pin: value.pin,
            },
            Command::ConfigureUpdates(value) => Self::ConfigureUpdates {
                device: id(&value.device)?,
                automatic: value.automatic,
            },
            Command::InstallUpdate(value) => Self::InstallUpdate {
                device: id(&value.device)?,
            },
            Command::Ask(value) => Self::Ask {
                device: id(&value.device)?,
                text: value.text,
            },
            Command::Logout(_) => Self::Logout {},
            Command::ListPhones(_) => Self::ListPhones {},
            Command::RevokePhone(value) => Self::RevokePhone {
                phone: id(&value.phone)?,
            },
            // Answered with a draft, not an output: `GatewayService::parent_command`.
            Command::GenerateHomework(_) => {
                return Err(Status::invalid_argument(
                    "Homework is generated on its own.",
                ))
            }
        })
    }
}
impl From<wire::GenerateHomework> for crate::domain::homework::Request {
    fn from(value: wire::GenerateHomework) -> Self {
        Self {
            subject: value.subject,
            topic: value.topic,
            context: value.context,
            grade: value.grade,
            question_count: value.question_count,
        }
    }
}
impl From<wire::ProviderConfig> for AiConfig {
    fn from(value: wire::ProviderConfig) -> Self {
        Self {
            provider: value.provider,
            model: value.model,
            endpoint: value.endpoint,
            api_key: value.api_key,
            max_microusd_per_token: value.max_microusd_per_token,
            revision: value.revision,
            destination: value.destination,
            generation: value.generation,
        }
    }
}
impl TryFrom<wire::DeviceCommandRequest> for protocol::DeviceCommand {
    type Error = Status;
    fn try_from(request: wire::DeviceCommandRequest) -> Result<Self, Status> {
        use wire::device_command_request::Command;
        let command = request
            .command
            .ok_or_else(|| Status::invalid_argument("Command required."))?;
        Ok(match command {
            Command::TalkAnswer(value) => Self::TalkAnswer {
                session: id(&value.session)?,
                sdp: value.sdp,
            },
            Command::Voices(_) => Self::Voices {},
            Command::Poll(_) => Self::Poll {},
            Command::Submit(wire::SubmitQuestion {
                speaker,
                turn,
                session,
                text,
                reading: Some(reading),
            }) => Self::Read {
                speaker: self::speaker(&speaker)?,
                turn: id(&turn)?,
                session: id(&session)?,
                text,
                task: match wire::ReadingTask::try_from(reading.task) {
                    Ok(wire::ReadingTask::ReadOut) => crate::domain::actions::ReadingTask::ReadOut,
                    Ok(wire::ReadingTask::Help) => crate::domain::actions::ReadingTask::Help,
                    _ => return Err(Status::invalid_argument("Reading task required.")),
                },
                page: reading.text,
            },
            Command::Submit(value) => Self::Submit {
                speaker: self::speaker(&value.speaker)?,
                turn: id(&value.turn)?,
                session: id(&value.session)?,
                text: value.text,
            },
            Command::PlaybackStatus(value) => Self::PlaybackStatus {
                turn: id(&value.turn)?,
            },
            Command::Complete(value) => Self::Complete {
                turn: id(&value.turn)?,
            },
            Command::Talk(value) => Self::Talk {
                session: id(&value.session)?,
                pcm: pcm(value.pcm)?,
            },
            Command::VerifyScreenPin(value) => Self::VerifyScreenPin { pin: value.pin },
            Command::ReportVersions(value) => Self::ReportVersions {
                state: protocol::UpdateState::from_code(value.state),
                installed: value.installed,
                available: value.available,
            },
            Command::ActionSpoken(value) => Self::ActionSpoken { text: value.text },
            Command::ReportEnrollment(value) => Self::ReportEnrollment {
                id: id(&value.id)?,
                stage: crate::domain::enrollment::Stage::from_report(value.stage)
                    .map_err(|_| Status::invalid_argument("Report recording or failed."))?,
                message: value.message,
            },
            Command::SubmitEnrollment(value) => Self::SubmitEnrollment {
                id: id(&value.id)?,
                samples: value
                    .samples
                    .into_iter()
                    .map(|sample| sample.values)
                    .collect(),
            },
            Command::ReportScreen(value) => Self::ReportScreen {
                request: if value.request.is_empty() {
                    None
                } else {
                    Some(id(&value.request)?)
                },
                volume: u8::try_from(value.volume)
                    .ok()
                    .filter(|level| *level <= 100)
                    .ok_or_else(|| Status::invalid_argument("Volume is 0 to 100."))?,
                theme: crate::domain::screen::ScreenTheme::from_code(value.theme),
                muted: value.muted,
            },
        })
    }
}
