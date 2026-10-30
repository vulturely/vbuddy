use crate::domain::configuration::Configuration;
use fambuddy::grpc::{
    self as wire, fam_buddy_gateway_service_client::FamBuddyGatewayServiceClient,
};
use std::{str::FromStr, time::Duration};
use tonic::{
    metadata::MetadataValue,
    transport::{Certificate, Channel, ClientTlsConfig},
    Request,
};

#[derive(Clone)]
pub struct Gateway {
    client: FamBuddyGatewayServiceClient<Channel>,
    authorization: MetadataValue<tonic::metadata::Ascii>,
}
impl Gateway {
    pub async fn connect(
        config: &Configuration,
        credential: &str,
        certificate: Vec<u8>,
    ) -> crate::Result<Self> {
        config.validate()?;
        if !credential.trim().starts_with("vrd_") {
            return Err("Paired credential required".into());
        }
        let endpoint = Channel::from_shared(config.gateway.clone())?
            .tls_config(ClientTlsConfig::new().ca_certificate(Certificate::from_pem(certificate)))?
            .connect_timeout(Duration::from_secs(3));
        let client = FamBuddyGatewayServiceClient::new(endpoint.connect().await?)
            .max_decoding_message_size(262144)
            .max_encoding_message_size(16384);
        Ok(Self {
            client,
            authorization: MetadataValue::from_str(&format!("Bearer {}", credential.trim()))?,
        })
    }
    fn authenticated<T>(&self, value: T) -> Request<T> {
        let mut request = Request::new(value);
        request
            .metadata_mut()
            .insert("authorization", self.authorization.clone());
        request
    }
    pub async fn command(
        &self,
        command: wire::device_command_request::Command,
    ) -> crate::Result<wire::GatewayOutput> {
        let mut request = self.authenticated(wire::DeviceCommandRequest {
            command: Some(command),
        });
        request.set_timeout(Duration::from_secs(3));
        self.client
            .clone()
            .device_command(request)
            .await
            .map_err(refusal)?
            .into_inner()
            .output
            .ok_or_else(|| "Missing gateway response".into())
    }
    pub async fn speak(
        &self,
        request: wire::SpeakDeviceRequest,
    ) -> crate::Result<tonic::Streaming<wire::SpeakDeviceResponse>> {
        let mut request = self.authenticated(request);
        request.set_timeout(Duration::from_secs(60));
        Ok(self
            .client
            .clone()
            .speak_device(request)
            .await
            .map_err(|_| "Family voice unavailable")?
            .into_inner())
    }
    pub async fn watch(&self) -> crate::Result<tonic::Streaming<wire::WatchDeviceResponse>> {
        Ok(self
            .client
            .clone()
            .watch_device(self.authenticated(wire::WatchDeviceRequest {}))
            .await
            .map_err(|_| "Gateway stream unavailable")?
            .into_inner())
    }
}
/// Keeps only the code of a PIN refusal (wrong or locked) for the screen to act on;
/// every other refusal stays a plain message.
pub fn refusal(status: tonic::Status) -> crate::Error {
    match status.code() {
        tonic::Code::PermissionDenied | tonic::Code::ResourceExhausted => {
            Box::new(tonic::Status::new(status.code(), "Screen PIN refused"))
        }
        _ => "Gateway denied request or unavailable".into(),
    }
}
/// The contract's `UpdateState` number; unknown numbers read as unknown.
fn update_state(code: i32) -> crate::domain::update::UpdateState {
    use crate::domain::update::UpdateState;
    match wire::UpdateState::try_from(code) {
        Ok(wire::UpdateState::Current) => UpdateState::Current,
        Ok(wire::UpdateState::Available) => UpdateState::Available,
        Ok(wire::UpdateState::Installing) => UpdateState::Installing,
        Ok(wire::UpdateState::Failed) => UpdateState::Failed,
        _ => UpdateState::Unknown,
    }
}
/// What the agent reports for the updater's status.
pub fn report(status: crate::domain::update::UpdateStatus) -> wire::ReportVersions {
    use crate::domain::update::UpdateState;
    let state = match status.state {
        UpdateState::Unknown => wire::UpdateState::Unspecified,
        UpdateState::Current => wire::UpdateState::Current,
        UpdateState::Available => wire::UpdateState::Available,
        UpdateState::Installing => wire::UpdateState::Installing,
        UpdateState::Failed => wire::UpdateState::Failed,
    };
    wire::ReportVersions {
        installed: status.installed,
        available: status.available,
        state: state as i32,
    }
}
pub fn snapshot(value: wire::GatewayOutput) -> crate::application::ports::runtime::Output {
    use crate::application::ports::runtime::*;
    Output {
        settings: value
            .settings
            .into_iter()
            .map(|s| Settings {
                device: s.device,
                wake_word: s.wake_word,
                muted: s.muted,
                camera_enabled: s.camera_enabled,
                captions_enabled: s.captions_enabled,
                screen_pin_set: s.screen_pin_set,
                on_device_ai: s.license.is_some_and(|license| {
                    license
                        .features
                        .iter()
                        .any(|feature| feature == fambuddy::domain::license::ON_DEVICE_AI)
                }),
                updates: crate::domain::update::UpdateSettings {
                    automatic: s.auto_update,
                    requested: s.update_requested,
                    reported: crate::domain::update::UpdateStatus {
                        installed: s.installed_version,
                        available: s.available_version,
                        state: update_state(s.update_state),
                    },
                },
            })
            .collect(),
        voices: value
            .voices
            .into_iter()
            .map(|s| Speaker {
                id: s.id,
                samples: s.samples.into_iter().map(|s| s.values).collect(),
            })
            .collect(),
        playback: value.playback.map(|p| Playback {
            turn: p.turn,
            text: p.text,
            expires_at: p.expires_at,
        }),
        playback_allowed: value.playback_allowed,
        authorized_playback: value.authorized_playback,
        camera_session: value
            .talk_offer
            .filter(|offer| offer.video)
            .map(|offer| offer.session),
        talk: value.talk,
    }
}

impl crate::application::ports::runtime::gateway::GatewayPort for Gateway {
    fn command(
        &self,
        command: wire::device_command_request::Command,
    ) -> crate::application::ports::runtime::gateway::Reply<wire::GatewayOutput> {
        let gateway = self.clone();
        Box::pin(async move { gateway.command(command).await })
    }
    fn watch(
        &self,
    ) -> crate::application::ports::runtime::gateway::Reply<
        tonic::codegen::BoxStream<wire::WatchDeviceResponse>,
    > {
        let gateway = self.clone();
        Box::pin(async move {
            Ok(Box::pin(gateway.watch().await?)
                as tonic::codegen::BoxStream<wire::WatchDeviceResponse>)
        })
    }
    fn speak(
        &self,
        request: wire::SpeakDeviceRequest,
    ) -> crate::application::ports::runtime::gateway::Reply<
        tonic::codegen::BoxStream<wire::SpeakDeviceResponse>,
    > {
        let gateway = self.clone();
        Box::pin(async move {
            Ok(Box::pin(gateway.speak(request).await?)
                as tonic::codegen::BoxStream<wire::SpeakDeviceResponse>)
        })
    }
}
