use super::{audio::AudioLease, ipc::peer_uid};
use crate::application::services::bridge::linux::Agent;
use fambuddy::grpc::{self as wire, device_command_request::Command};
use serde_json::json;
use std::{
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    sync::Arc,
    time::{Duration, Instant},
};
pub type Shutdown = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;
pub async fn run(agent: Arc<Agent>) -> crate::Result<()> {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    run_until(
        agent,
        Box::pin(async move {
            tokio::select! {_=tokio::signal::ctrl_c()=>{},_=terminate.recv()=>{}}
        }),
    )
    .await
}
pub async fn run_until(agent: Arc<Agent>, shutdown: Shutdown) -> crate::Result<()> {
    AudioLease::initialize(&agent.config.socket)?;
    agent.configure_media()?;
    match std::fs::symlink_metadata(&agent.config.socket) {
        Ok(metadata) => {
            if !metadata.file_type().is_socket() {
                return Err("Capture path is not socket".into());
            }
            std::fs::remove_file(&agent.config.socket)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let listener = UnixListener::bind(&agent.config.socket)?;
    std::fs::set_permissions(&agent.config.socket, std::fs::Permissions::from_mode(0o660))?;
    listener.set_nonblocking(true)?;
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watchdog_stop = Arc::clone(&stopped);
    let watchdog_agent = Arc::clone(&agent);
    let watchdog = std::thread::spawn(move || {
        let mut stale = false;
        while !watchdog_stop.load(std::sync::atomic::Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(25));
            let fresh = watchdog_agent
                .bridge
                .lock()
                .expect("Bridge poisoned")
                .fresh(Instant::now());
            if !fresh && !stale {
                watchdog_agent.fail_closed();
            }
            stale = !fresh;
        }
    });
    let capture = Arc::clone(&agent);
    let capture_stop = Arc::clone(&stopped);
    let server = std::thread::spawn(move || {
        while !capture_stop.load(std::sync::atomic::Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    if serve(&capture, stream, Instant::now() + Duration::from_secs(3)).is_err() {
                        capture.fail_closed();
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => {
                    capture.fail_closed();
                    break;
                }
            }
        }
    });
    let watch = async {
        loop {
            let result = async {
                let mut events = agent.gateway.watch().await?;
                let mut roster_seen = false;
                use tonic::codegen::tokio_stream::StreamExt;
                while let Some(event) = events.next().await {
                    let event = event?;
                    let mut output = event.output.ok_or("Missing authenticated event")?;
                    let seen = Instant::now();
                    let offer = output.talk_offer.clone();
                    let refresh = {
                        let bridge = agent.bridge.lock().map_err(|_| "Bridge poisoned")?;
                        !roster_seen
                            || output
                                .settings
                                .first()
                                .is_some_and(|settings| settings.muted != bridge.settings.muted)
                    };
                    if refresh {
                        match tokio::time::timeout(
                            crate::application::ports::runtime::FRESHNESS,
                            agent.gateway.command(Command::Voices(wire::NoArguments {})),
                        )
                        .await
                        {
                            Ok(Ok(roster)) => {
                                output.voices = roster.voices;
                                roster_seen = true;
                            }
                            _ => {
                                agent.fail_closed();
                                if let Some(playback) = output.playback {
                                    let _ = agent
                                        .gateway
                                        .command(Command::Complete(wire::TurnTarget {
                                            turn: playback.turn,
                                        }))
                                        .await;
                                }
                                return Err("Authenticated voice roster unavailable".into());
                            }
                        }
                    } else {
                        output.voices = agent
                            .bridge
                            .lock()
                            .map_err(|_| "Bridge poisoned")?
                            .voices
                            .iter()
                            .map(|speaker| wire::Speaker {
                                id: speaker.id.clone(),
                                samples: speaker
                                    .samples
                                    .iter()
                                    .map(|values| wire::SpeakerSample {
                                        values: values.clone(),
                                    })
                                    .collect(),
                            })
                            .collect();
                    }
                    agent.receive_at(output, seen)?;
                    let media = agent.media.lock().map_err(|_| "Media poisoned")?.clone();
                    if let Some(media) = media {
                        tokio::spawn(async move {
                            let _ = media.lock().await.update(offer).await;
                        });
                    }
                }
                Err::<(), crate::Error>("Gateway disconnected".into())
            }
            .await;
            if result.is_err() {
                agent.fail_closed();
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    tokio::select! {_=watch=>{},_=shutdown=>{}}
    stopped.store(true, std::sync::atomic::Ordering::Release);
    agent.fail_closed();
    let _ = server.join();
    let _ = watchdog.join();
    let media = agent.media.lock().map_err(|_| "Media poisoned")?.clone();
    if let Some(media) = media {
        media.lock().await.close().await;
    }
    std::fs::remove_file(&agent.config.socket)?;
    Ok(())
}

fn serve(agent: &Arc<Agent>, mut stream: UnixStream, deadline: Instant) -> crate::Result<()> {
    if peer_uid(&stream)? != agent.config.capture_uid {
        return Err("Capture peer denied".into());
    }
    let data = super::unix::read_line(&mut stream, 360000, deadline)?;
    let result = serde_json::from_slice(&data)
        .map_err(crate::Error::from)
        .and_then(|v| agent.capture(v));
    let value = match result {
        Ok(v) => v,
        Err(_) => {
            agent.fail_closed();
            json!({"error":"Capture denied"})
        }
    };
    let mut encoded = serde_json::to_vec(&value)?;
    if encoded.len() > 262143 {
        return Err("Capture response too large".into());
    }
    encoded.push(b'\n');
    super::unix::write_all(
        &mut stream,
        &encoded,
        Instant::now() + Duration::from_secs(3),
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/linux/agent.rs"]
mod tests;
