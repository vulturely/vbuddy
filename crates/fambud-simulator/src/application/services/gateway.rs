//! Gateway RPC workflows; presentation never handles device credentials.
use super::session::DeviceSession;
use crate::{
    application::{
        models::{Event, ParentCommand, ParentResult},
        ports::credentials::{CredentialRepository, Error},
    },
    domain::{credentials::DeviceCredential, simulator},
    proto::v1::{self as p, robot_gateway_service_client::RobotGatewayServiceClient},
};
use chrono::Utc;
use std::{path::Path, time::Duration};
use tonic::{
    transport::{Channel, Endpoint},
    Request,
};
use uuid::Uuid;

pub struct SimulatorService<R> {
    repository: R,
    client: RobotGatewayServiceClient<Channel>,
}

impl<R: CredentialRepository> SimulatorService<R> {
    pub fn new(endpoint: &str, repository: R) -> Result<Self, Error> {
        Ok(Self {
            repository,
            client: RobotGatewayServiceClient::new(endpoint_config(endpoint)?.connect_lazy()),
        })
    }

    pub fn start(&self, path: &Path) -> Result<DeviceSession, Error> {
        Ok(DeviceSession {
            credential: self.repository.load(path)?,
            simulator: simulator::Simulator::default(),
        })
    }

    pub async fn pair(
        &mut self,
        token: String,
        path: &Path,
        display_name: String,
    ) -> Result<String, Error> {
        if self.repository.exists(path) {
            return Err("Credential file already exists; choose a new file.".into());
        }
        let response = self
            .client
            .pair_robot(p::PairRobotRequest {
                token,
                display_name,
                capabilities: simulator::capabilities(),
                firmware: simulator::FIRMWARE.into(),
            })
            .await?
            .into_inner();
        let device = response.device.ok_or("Missing paired device")?;
        self.repository.save_new(
            path,
            &DeviceCredential {
                device: device.id.clone(),
                token: response.credential,
            },
        )?;
        Ok(device.id)
    }

    pub async fn parent_command(
        &mut self,
        token: &str,
        command: ParentCommand,
    ) -> Result<ParentResult, Error> {
        Ok(match command {
            ParentCommand::Token { profile } => {
                let response = self
                    .client
                    .create_robot_pairing(request(
                        token,
                        p::CreateRobotPairingRequest {
                            profile_id: profile,
                        },
                    )?)
                    .await?
                    .into_inner();
                ParentResult::Token {
                    token: response.token,
                    expires_at: response.expires_at,
                }
            }
            ParentCommand::List { profile } => ParentResult::Devices(
                self.client
                    .list_robots(request(
                        token,
                        p::ListRobotsRequest {
                            profile_id: profile,
                        },
                    )?)
                    .await?
                    .into_inner()
                    .devices,
            ),
            ParentCommand::Issue {
                target,
                practice,
                version,
            } => {
                let response = self
                    .client
                    .issue_robot_command(request(
                        token,
                        p::IssueRobotCommandRequest {
                            command_id: Uuid::new_v4().to_string(),
                            target,
                            nonce: Uuid::new_v4().to_string(),
                            expires_at: (Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
                            practice_id: practice,
                            practice_version: version,
                        },
                    )?)
                    .await?
                    .into_inner();
                let command = response.command.ok_or("Missing command")?;
                ParentResult::Issued {
                    command: command.command_id,
                    expires_at: command.expires_at,
                }
            }
            ParentCommand::Cancel { command } => {
                self.client
                    .cancel_robot_command(request(
                        token,
                        p::CancelRobotCommandRequest {
                            command_id: command,
                        },
                    )?)
                    .await?;
                ParentResult::Done
            }
            ParentCommand::Revoke { device } => {
                self.client
                    .revoke_robot(request(token, p::RevokeRobotRequest { device_id: device })?)
                    .await?;
                ParentResult::Done
            }
        })
    }

    pub async fn poll(
        &mut self,
        session: &mut DeviceSession,
        mut emit: impl FnMut(Event),
    ) -> Result<(), Error> {
        let token = &session.credential.token;
        let result = async {
            self.client
                .robot_heartbeat(
                    request(
                        token,
                        p::RobotHeartbeatRequest {
                            battery_percent: 100,
                            firmware: simulator::FIRMWARE.into(),
                            capabilities: simulator::capabilities(),
                        },
                    )
                    .map_err(|_| tonic::Status::invalid_argument("Invalid credential"))?,
                )
                .await?;
            Ok::<_, tonic::Status>(
                self.client
                    .poll_robot(
                        request(token, p::PollRobotRequest {})
                            .map_err(|_| tonic::Status::invalid_argument("Invalid credential"))?,
                    )
                    .await?
                    .into_inner()
                    .command,
            )
        }
        .await;
        match result {
            Ok(Some(mut command)) => {
                let changed = session.receive(command.clone())?;
                for state in ["accepted", "running"] {
                    if (state == "accepted" && command.state == "queued")
                        || (state == "running" && command.state == "accepted")
                    {
                        match self
                            .client
                            .acknowledge_robot(request(
                                &session.credential.token,
                                p::AcknowledgeRobotRequest {
                                    command_id: command.command_id.clone(),
                                    nonce: command.nonce.clone(),
                                    state: state.into(),
                                },
                            )?)
                            .await
                        {
                            Ok(_) => command.state = state.into(),
                            Err(error) => {
                                session.simulator.clear();
                                emit(Event::AcknowledgementUnavailable(error.code()));
                                break;
                            }
                        }
                    }
                }
                if command.state == "running" {
                    session.receive(command)?;
                    if changed {
                        emit(session.prompt());
                    }
                }
            }
            Ok(None) => {
                if let Some(event) = session.stop() {
                    emit(event);
                }
            }
            Err(error) => {
                session.simulator.clear();
                emit(Event::GatewayUnavailable(error.code()));
            }
        }
        Ok(())
    }

    pub async fn answer(
        &mut self,
        session: &mut DeviceSession,
        answer: String,
        mut emit: impl FnMut(Event),
    ) -> Result<(), Error> {
        let answer = match session.prepare_answer(answer, Utc::now())? {
            Ok(request) => request,
            Err(event) => {
                emit(event);
                return Ok(());
            }
        };
        match self
            .client
            .answer_robot(request(&session.credential.token, answer)?)
            .await
        {
            Ok(response) => session.accept_answer(response.into_inner(), emit)?,
            Err(error) => {
                session.simulator.clear();
                emit(Event::AnswerUnavailable(error.code()));
            }
        }
        Ok(())
    }
}

fn request<T>(token: &str, body: T) -> Result<Request<T>, Error> {
    let mut request = Request::new(body);
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse()?);
    Ok(request)
}

pub(in crate::application) fn endpoint_config(endpoint: &str) -> Result<Endpoint, Error> {
    let url = reqwest::Url::parse(endpoint)?;
    if url.scheme() != "https"
        && !(url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
    {
        return Err("Use HTTPS outside loopback.".into());
    }
    let mut endpoint = Endpoint::from_shared(endpoint.to_string())?
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(5));
    if url.scheme() == "https" {
        endpoint =
            endpoint.tls_config(tonic::transport::ClientTlsConfig::new().with_native_roots())?;
    }
    Ok(endpoint)
}
