//! Outbound-only TLS connection to the administrator-pinned Vulture relay.
use super::{dispatch, wire as p, worker::Worker, Binding};
use crate::{
    application::{remote_store::RemoteChannel, Hub},
    domain::Error,
};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};
use tokio::sync::watch;
use tonic::{
    transport::{Channel, ClientTlsConfig, Endpoint},
    Request,
};
use uuid::Uuid;
type Client = p::fam_buddy_relay_service_client::FamBuddyRelayServiceClient<Channel>;

fn authenticated<T>(value: T, credential: &str) -> Result<Request<T>, Error> {
    let mut request = Request::new(value);
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {credential}")
            .parse()
            .map_err(|_| Error::Invalid)?,
    );
    Ok(request)
}
async fn publish(
    hub: &Hub,
    client: &mut Client,
    remote: &RemoteChannel,
    payload: Value,
) -> Result<(), Error> {
    let ciphertext = hub
        .seal_remote(remote.session.binding.channel, payload)
        .await?;
    publish_ciphertext(client, remote, ciphertext).await
}
async fn publish_ciphertext(
    client: &mut Client,
    remote: &RemoteChannel,
    ciphertext: Vec<u8>,
) -> Result<(), Error> {
    let mut request = authenticated(
        p::PublishEnvelopeRequest {
            channel: remote.session.binding.channel.to_string(),
            ciphertext,
        },
        &remote.credential,
    )?;
    request.set_timeout(Duration::from_secs(5));
    client
        .publish_envelope(request)
        .await
        .map_err(|_| Error::Invalid)?;
    Ok(())
}
async fn connected(
    hub: &Hub,
    remote: &RemoteChannel,
    stop: &mut watch::Receiver<()>,
) -> Result<(), Error> {
    let establish = async {
        let channel = Endpoint::from_shared(remote.origin.clone())
            .map_err(|_| Error::Invalid)?
            .tls_config(ClientTlsConfig::new().with_native_roots())
            .map_err(|_| Error::Invalid)?
            .connect_timeout(Duration::from_secs(10))
            .connect()
            .await
            .map_err(|_| Error::Invalid)?;
        if !super::reconciliation::reconcile(hub, remote, channel.clone()).await? {
            return Ok(None);
        }
        let status_channel = channel.clone();
        let mut client = Client::new(channel)
            .max_decoding_message_size(140_000)
            .max_encoding_message_size(140_000);
        let incoming = client
            .watch_envelopes(authenticated(
                p::WatchEnvelopesRequest {
                    channel: remote.session.binding.channel.to_string(),
                },
                &remote.credential,
            )?)
            .await
            .map_err(|_| Error::Invalid)?
            .into_inner();
        Ok::<_, Error>(Some((client, incoming, status_channel)))
    };
    let connection = tokio::select! {
        biased;
        _ = stop.changed() => return Ok(()),
        result = establish => result?,
    };
    let Some((mut client, mut incoming, status_channel)) = connection else {
        return Ok(());
    };
    let mut changes = hub.subscribe();
    let mut revalidate = tokio::time::interval(Duration::from_secs(5));
    let mut watch: Option<String> = None;
    let mut previous = String::new();
    let mut media: Option<(Uuid, String, Option<String>)> = None;
    let binding: &Binding = &remote.session.binding;
    // Homework takes the on-device AI up to a few minutes, so it runs beside this loop
    // (which keeps checking revocation) and its reply is published when it is done. One
    // at a time: the model writes one draft at a time anyway.
    let (written, mut homework) = tokio::sync::mpsc::channel::<Value>(1);
    let mut writing = false;
    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => return Ok(()),
            frame = incoming.message() => {
                let frame = frame.map_err(|_| Error::Invalid)?.ok_or(Error::Invalid)?;
                if frame.ready { continue; }
                let (parent, envelope) = match hub.open_remote(binding.channel, &frame.ciphertext).await {
                    Ok(value) => value,
                    Err(_) => continue, // Forged or replayed packets never dispatch.
                };
                let request: dispatch::RemoteRequest = serde_json::from_value(envelope.payload).map_err(|_| Error::Invalid)?;
                if request.homework.is_some() {
                    if writing {
                        publish(hub, &mut client, remote, json!({"request":envelope.id,"error":"The FamBuddy is already writing homework. Try again in a moment."})).await?;
                        continue;
                    }
                    writing = true;
                    let (hub, binding, written) = (hub.clone(), binding.clone(), written.clone());
                    tokio::spawn(async move {
                        let payload = match dispatch::homework(&hub, parent, &binding, request).await {
                            Ok(draft) => json!({"request":envelope.id,"homework":draft}),
                            Err(error) => json!({"request":envelope.id,"error":error.to_string()}),
                        };
                        let _ = written.send(payload).await;
                    });
                    continue;
                }
                // Prepare only an empty acknowledgement while the channel is active;
                // publish it only after revocation succeeds. No content follows revocation.
                let media_token = request.media.as_ref().map(|_|request.token.clone());
                let terminal = matches!(request.command, crate::protocol::ParentCommand::Logout {} | crate::protocol::ParentCommand::Revoke { .. });
                let acknowledgement = if terminal {
                    Some(hub.seal_remote(binding.channel, json!({"request":envelope.id,"output":{"settings":[],"turns":[]}})).await?)
                } else { None };
                let result = dispatch::execute(hub, parent, binding, request).await;
                let payload = match result {
                    Ok((output, token)) => {
                        if let Some(ciphertext) = acknowledgement {
                            publish_ciphertext(&mut client, remote, ciphertext).await?;
                            return Ok(());
                        }
                        if let Some(token) = token { watch = Some(token); }
                        if let (Some(token),Some(session))=(media_token,output.talk) {media=Some((session,token,None));}
                        json!({"request":envelope.id,"output":output})
                    },
                    Err(error) => json!({"request":envelope.id,"error":error.to_string()}),
                };
                // Never retry an ambiguous command or ciphertext submission.
                publish(hub, &mut client, remote, payload).await?;
            },
            Some(payload) = homework.recv() => {
                writing = false;
                // Published only while the channel still serves: revocation ends this loop.
                publish(hub, &mut client, remote, payload).await?;
            },
            changed = changes.changed() => { changed.map_err(|_| Error::Invalid)?; },
            _ = revalidate.tick() => {
                if !super::reconciliation::reconcile(hub,remote,status_channel.clone()).await? { return Ok(()); }
            },
        }
        if let Some((session, token, previous_answer)) = &mut media {
            match hub.peek_media_answer(token, binding.device, *session).await {
                Ok(Some(answer)) if previous_answer.as_ref() != Some(&answer) => {
                    publish(
                        hub,
                        &mut client,
                        remote,
                        json!({"media":{"session":session,"answer":answer}}),
                    )
                    .await?;
                    *previous_answer = Some(answer);
                }
                Ok(_) => {}
                Err(_) => {
                    publish(
                        hub,
                        &mut client,
                        remote,
                        json!({"media":{"session":session,"error":"Live media permission ended"}}),
                    )
                    .await?;
                    media = None;
                }
            }
        }
        if let Some(token) = &watch {
            let output = dispatch::snapshot(hub, remote.parent, binding, token).await?;
            let snapshot = serde_json::to_string(&output).map_err(|_| Error::Invalid)?;
            if previous != snapshot {
                publish(hub, &mut client, remote, json!({"output":output})).await?;
                previous = snapshot;
            }
        }
    }
}
async fn run(hub: Hub, remote: RemoteChannel, mut stop: watch::Receiver<()>) {
    let mut delay = 1;
    loop {
        if connected(&hub, &remote, &mut stop).await.is_ok() {
            return;
        }
        tokio::select! {
            biased;
            _ = stop.changed() => return,
            _ = tokio::time::sleep(Duration::from_secs(delay)) => {},
        }
        delay = (delay * 2).min(30);
    }
}
/// Local operations remain available even when the optional relay is unreachable.
pub fn start(hub: Hub) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tasks: HashMap<Uuid, Worker> = HashMap::new();
        let mut changes = hub.subscribe();
        let mut check = tokio::time::interval(Duration::from_secs(5));
        loop {
            match hub.remote_channels().await {
                Ok(channels) => {
                    tasks.retain(|id, _| {
                        channels
                            .iter()
                            .any(|channel| channel.session.binding.channel == *id)
                    });
                    for channel in channels {
                        let id = channel.session.binding.channel;
                        tasks.entry(id).or_insert_with(|| {
                            Worker::start(|stop| run(hub.clone(), channel, stop))
                        });
                    }
                }
                Err(_) => {
                    tasks.clear();
                }
            }
            tokio::select! {
                _ = check.tick() => {},
                result = changes.changed() => if result.is_err() { break; },
            }
        }
        drop(tasks);
    })
}
