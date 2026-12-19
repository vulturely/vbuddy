//! Decrypted requests still pass through the existing local approval gates.
use crate::{
    application::Hub,
    domain::Error,
    protocol::{Output, ParentCommand},
    relay::Binding,
};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteRequest {
    pub token: String,
    pub command: ParentCommand,
    #[serde(default)]
    pub watch: bool,
    #[serde(default)]
    pub media: Option<RemoteMedia>,
    /// Homework from the device's on-device AI, away from home (`GenerateHomework` on
    /// the home network). It travels with a `list` of the bound family as its command.
    #[serde(default)]
    pub homework: Option<RemoteHomework>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteHomework {
    pub device: Uuid,
    pub subject: String,
    pub topic: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub grade: String,
    pub question_count: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteMedia {
    pub device: Uuid,
    pub offer: String,
    pub video: bool,
    pub ice_servers: Vec<crate::domain::media::IceServer>,
}
fn validate(command: &ParentCommand, binding: &Binding) -> Result<(), Error> {
    let allowed = match command {
        ParentCommand::List { family } => *family == binding.family,
        ParentCommand::ConfigureCamera { device, .. }
        | ParentCommand::ConfigureCaptions { device, .. }
        | ParentCommand::ConfigureScreenPin { device, .. }
        | ParentCommand::ConfigureUpdates { device, .. }
        | ParentCommand::InstallUpdate { device }
        | ParentCommand::Configure { device, .. }
        | ParentCommand::Approve { device, .. }
        | ParentCommand::Edit { device, .. }
        | ParentCommand::Revise { device, .. }
        | ParentCommand::LabelVoice { device, .. }
        | ParentCommand::RemoveVoice { device, .. }
        | ParentCommand::Rename { device, .. }
        | ParentCommand::EnrollVoice { device, .. }
        | ParentCommand::ConfigureScreen { device, .. }
        | ParentCommand::InstallLicense { device, .. }
        | ParentCommand::ConfigureAiMode { device, .. }
        | ParentCommand::AskCloud { device, .. }
        | ParentCommand::Answer { device, .. }
        | ParentCommand::Cancel { device, .. }
        | ParentCommand::Announce { device, .. }
        | ParentCommand::Ask { device, .. }
        | ParentCommand::Revoke { device } => *device == binding.device,
        ParentCommand::Logout {} | ParentCommand::ListPhones {} => true,
        ParentCommand::RevokePhone { .. } => true,
        ParentCommand::SaveProvider { device, .. } => *device == binding.device,
        ParentCommand::Talk { device, pcm, .. } => *device == binding.device && pcm.is_none(),
        ParentCommand::StopTalk { device, .. } => *device == binding.device,
        ParentCommand::StartTalk { .. } => false,
    };
    if allowed {
        Ok(())
    } else {
        Err(Error::Forbidden)
    }
}
fn scope(mut output: Output, binding: &Binding) -> Output {
    output
        .settings
        .retain(|value| value.device == binding.device);
    output
        .turns
        .retain(|value| value.scope.device == binding.device);
    output
        .captions
        .retain(|value| value.device == binding.device);
    output
        .voice_labels
        .retain(|value| value.device == binding.device);
    output
}
pub async fn execute(
    hub: &Hub,
    parent: Uuid,
    binding: &Binding,
    request: RemoteRequest,
) -> Result<(Output, Option<String>), Error> {
    hub.remote_parent(&request.token, parent).await?;
    if request.homework.is_some() {
        // Homework has its own path (`homework`) so it never holds up other commands.
        return Err(Error::Invalid);
    }
    validate(&request.command, binding)?;
    if let Some(media) = request.media {
        if request.watch
            || !matches!(request.command, ParentCommand::List { .. })
            || media.device != binding.device
            || media.ice_servers.is_empty()
        {
            return Err(Error::Forbidden);
        }
        let session = hub
            .open_media(
                &request.token,
                media.device,
                media.offer,
                crate::domain::media::MediaOptions {
                    video: media.video,
                    ice_servers: media.ice_servers,
                },
            )
            .await?;
        return Ok((
            Output {
                talk: Some(session),
                ..Output::default()
            },
            None,
        ));
    }
    if let ParentCommand::Talk {
        device, session, ..
    } = &request.command
    {
        hub.talk_answer(&request.token, *device, *session).await?;
        return Ok((
            Output {
                talk: Some(*session),
                ..Output::default()
            },
            None,
        ));
    }
    if request.watch && !matches!(request.command, ParentCommand::List { .. }) {
        return Err(Error::Invalid);
    }
    let watch = request.watch.then(|| request.token.clone());
    let output = hub.parent(&request.token, request.command).await?;
    Ok((scope(output, binding), watch))
}
/// Homework written by the bound device's on-device AI for a paired parent. It is never
/// stored, spoken or shown on the device, exactly as on the home network.
pub async fn homework(
    hub: &Hub,
    parent: Uuid,
    binding: &Binding,
    request: RemoteRequest,
) -> Result<crate::domain::homework::Draft, Error> {
    hub.remote_parent(&request.token, parent).await?;
    let homework = request.homework.ok_or(Error::Invalid)?;
    let paired_list =
        matches!(request.command, ParentCommand::List { family } if family == binding.family);
    if !paired_list || request.watch || request.media.is_some() || homework.device != binding.device
    {
        return Err(Error::Forbidden);
    }
    hub.generate_homework(
        &request.token,
        homework.device,
        crate::domain::homework::Request {
            subject: homework.subject,
            topic: homework.topic,
            context: homework.context,
            grade: homework.grade,
            question_count: homework.question_count,
        },
    )
    .await
}
pub async fn snapshot(
    hub: &Hub,
    parent: Uuid,
    binding: &Binding,
    token: &str,
) -> Result<Output, Error> {
    hub.remote_parent(token, parent).await?;
    Ok(scope(
        hub.parent(
            token,
            ParentCommand::List {
                family: binding.family,
            },
        )
        .await?,
        binding,
    ))
}
