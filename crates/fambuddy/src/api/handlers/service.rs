use crate::{
    application::Hub,
    grpc::{self as wire, fam_buddy_gateway_service_server::FamBuddyGatewayService},
};
use tonic::{Request, Response, Status};

pub(in crate::api) struct GatewayService(pub Hub);

pub(super) fn bearer<T>(request: &Request<T>) -> Result<String, Status> {
    request
        .metadata()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        // Durable endpoint grants require the authenticated cloud relay boundary.
        .filter(|token| !token.starts_with("vrp_"))
        .map(str::to_owned)
        .ok_or_else(|| Status::unauthenticated("Paired parent or device access required."))
}

#[tonic::async_trait]
impl FamBuddyGatewayService for GatewayService {
    async fn enable_remote(
        &self,
        request: Request<wire::EnableRemoteRequest>,
    ) -> Result<Response<wire::EnableRemoteResponse>, Status> {
        #[cfg(feature = "remote-relay")]
        {
            super::remote::enable(&self.0, request).await
        }
        #[cfg(not(feature = "remote-relay"))]
        {
            let _ = request;
            Err(Status::unimplemented(
                "Remote approvals are not enabled in this build",
            ))
        }
    }
    async fn disable_remote(
        &self,
        request: Request<wire::DisableRemoteRequest>,
    ) -> Result<Response<wire::DisableRemoteResponse>, Status> {
        #[cfg(feature = "remote-relay")]
        {
            super::remote::disable(&self.0, request).await
        }
        #[cfg(not(feature = "remote-relay"))]
        {
            let _ = request;
            Err(Status::unimplemented(
                "Remote approvals are not enabled in this build",
            ))
        }
    }

    type OpenTalkStream = super::talk::TalkStream;
    async fn open_talk(
        &self,
        request: Request<wire::OpenTalkRequest>,
    ) -> Result<Response<Self::OpenTalkStream>, Status> {
        super::talk::open(self.0.clone(), request).await
    }

    type SpeakDeviceStream = super::stream::SpeechStream;
    async fn speak_device(
        &self,
        request: Request<wire::SpeakDeviceRequest>,
    ) -> Result<Response<Self::SpeakDeviceStream>, Status> {
        #[cfg(feature = "remote-relay")]
        {
            super::speech::speak(self.0.clone(), request).await
        }
        #[cfg(not(feature = "remote-relay"))]
        {
            let _ = request;
            Err(Status::unavailable(
                "The family voice is not enabled in this build",
            ))
        }
    }

    type WatchParentStream = super::stream::ParentStream;
    type WatchDeviceStream = super::stream::DeviceStream;

    async fn watch_parent(
        &self,
        request: Request<wire::WatchParentRequest>,
    ) -> Result<Response<Self::WatchParentStream>, Status> {
        super::stream::parent(self.0.clone(), request).await
    }

    async fn watch_device(
        &self,
        request: Request<wire::WatchDeviceRequest>,
    ) -> Result<Response<Self::WatchDeviceStream>, Status> {
        super::stream::device(self.0.clone(), request).await
    }

    async fn pair_phone(
        &self,
        request: Request<wire::PairPhoneRequest>,
    ) -> Result<Response<wire::PairPhoneResponse>, Status> {
        let paired = self.0.pair_phone(&request.into_inner().code).await?;
        Ok(Response::new(wire::PairPhoneResponse {
            token: paired.token,
            family: paired.family.to_string(),
            expires_at: paired.expires_at.to_rfc3339(),
        }))
    }
    async fn mint_setup_code(
        &self,
        request: Request<wire::MintSetupCodeRequest>,
    ) -> Result<Response<wire::MintSetupCodeResponse>, Status> {
        super::pairing::mint(&self.0, request).await
    }
    async fn parent_command(
        &self,
        request: Request<wire::ParentCommandRequest>,
    ) -> Result<Response<wire::ParentCommandResponse>, Status> {
        use wire::parent_command_request::Command;
        let token = bearer(&request)?;
        let mut request = request.into_inner();
        if let Some(Command::GenerateHomework(value)) = request
            .command
            .take_if(|command| matches!(command, Command::GenerateHomework(_)))
        {
            let device = value
                .device
                .parse()
                .map_err(|_| Status::invalid_argument("Invalid device."))?;
            let draft = self
                .0
                .generate_homework(&token, device, value.into())
                .await?;
            return Ok(Response::new(wire::ParentCommandResponse {
                output: None,
                homework: Some(draft.into()),
            }));
        }
        let output = self.0.parent(&token, request.try_into()?).await?;
        Ok(Response::new(wire::ParentCommandResponse {
            output: Some(output.try_into()?),
            homework: None,
        }))
    }
    async fn device_command(
        &self,
        request: Request<wire::DeviceCommandRequest>,
    ) -> Result<Response<wire::DeviceCommandResponse>, Status> {
        let token = bearer(&request)?;
        let command = request.into_inner().try_into()?;
        let output = self.0.device(&token, command).await?;
        Ok(Response::new(wire::DeviceCommandResponse {
            output: Some(output.try_into()?),
        }))
    }
}
