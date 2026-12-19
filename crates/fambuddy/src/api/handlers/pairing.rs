//! Minting a one-use setup code for a parent standing at the device's own screen.
use crate::{application::Hub, domain::pairing::SetupScope, grpc as wire};
use tonic::{Request, Response, Status};

/// The reply carries the code and nothing else, which is the whole reason this is its own
/// RPC: `GatewayOutput` is also a parent's response body and the watch stream payload.
pub(super) async fn mint(
    hub: &Hub,
    request: Request<wire::MintSetupCodeRequest>,
) -> Result<Response<wire::MintSetupCodeResponse>, Status> {
    let token = super::service::bearer(&request)?;
    let request = request.into_inner();
    let minted = hub
        .screen_setup_code(&token, &request.pin, scope(request.scope)?)
        .await?;
    Ok(Response::new(wire::MintSetupCodeResponse {
        code: minted.code,
        expires_at_ms: minted.expires_at,
        // The screen puts this in the QR so a parent never reads a hex fingerprint
        // aloud. It is public: it names the certificate, it does not authorize anything.
        fingerprint: hub.certificate_fingerprint().unwrap_or_default().to_owned(),
    }))
}

/// An unset or unknown scope is refused rather than defaulted: which code to mint decides
/// how it will be redeemed, so guessing it would be guessing a trust boundary.
fn scope(value: i32) -> Result<SetupScope, Status> {
    match wire::SetupScope::try_from(value) {
        Ok(wire::SetupScope::Lan) => Ok(SetupScope::Lan),
        #[cfg(feature = "remote-relay")]
        Ok(wire::SetupScope::Relay) => Ok(SetupScope::Relay),
        #[cfg(not(feature = "remote-relay"))]
        Ok(wire::SetupScope::Relay) => Err(Status::unimplemented(
            "Remote approvals are not enabled in this build",
        )),
        Ok(wire::SetupScope::Unspecified) | Err(_) => {
            Err(Status::invalid_argument("Unknown setup code kind."))
        }
    }
}
