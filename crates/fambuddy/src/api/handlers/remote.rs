use super::service::bearer;
use crate::{
    application::{Hub, RemoteSetup},
    grpc as wire,
    relay::Peer,
};
use tonic::{Request, Response, Status};
use uuid::Uuid;
fn id(value: &str) -> Result<Uuid, Status> {
    Uuid::parse_str(value).map_err(|_| Status::invalid_argument("Invalid remote binding"))
}
pub(super) async fn enable(
    hub: &Hub,
    request: Request<wire::EnableRemoteRequest>,
) -> Result<Response<wire::EnableRemoteResponse>, Status> {
    let token = bearer(&request)?;
    let input = request.into_inner();
    let peer = input
        .peer
        .ok_or_else(|| Status::invalid_argument("Paired endpoint key required"))?;
    let enrollment = hub
        .enable_remote(
            &token,
            RemoteSetup {
                device: id(&input.device)?,
                channel: id(&input.channel)?,
                origin: input.origin,
                credential: input.device_credential,
                peer: Peer {
                    account_id: peer.account_id,
                    device_id: peer.device_id,
                    fingerprint: peer.fingerprint,
                    key_package: peer.key_package,
                },
            },
        )
        .await?;
    let own = enrollment.session.own;
    Ok(Response::new(wire::EnableRemoteResponse {
        device_peer: Some(wire::RelayPeer {
            account_id: own.account_id,
            device_id: own.device_id,
            fingerprint: own.fingerprint,
            key_package: own.key_package,
        }),
        welcome: enrollment.welcome,
    }))
}
pub(super) async fn disable(
    hub: &Hub,
    request: Request<wire::DisableRemoteRequest>,
) -> Result<Response<wire::DisableRemoteResponse>, Status> {
    let token = bearer(&request)?;
    hub.disable_remote(&token, id(&request.into_inner().channel)?)
        .await?;
    Ok(Response::new(wire::DisableRemoteResponse {}))
}
