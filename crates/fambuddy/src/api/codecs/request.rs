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
        })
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
                speaker: id(&speaker)?,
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
                speaker: id(&value.speaker)?,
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
        })
    }
}
