use crate::application::ports::runtime::gateway::GatewayPort;
use fambuddy::grpc::{self as wire, device_command_request::Command};
use std::{
    ffi::c_void,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use webrtc::{
    api::{media_engine::MediaEngine, APIBuilder},
    ice_transport::ice_server::RTCIceServer,
    media::Sample,
    peer_connection::{
        configuration::RTCConfiguration, sdp::session_description::RTCSessionDescription,
        RTCPeerConnection,
    },
    rtp_transceiver::rtp_codec::{RTCRtpCodecCapability, RTPCodecType},
    track::{
        track_local::{track_local_static_sample::TrackLocalStaticSample, TrackLocal},
        track_remote::TrackRemote,
    },
};
type Authority = Arc<dyn Fn(&str, bool) -> bool + Send + Sync>;
type Playback = Arc<dyn Fn(&str, Vec<u8>) + Send + Sync>;
type Signaling = Arc<
    dyn Fn(
            wire::TalkDescription,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::Result<()>> + Send>>
        + Send
        + Sync,
>;

struct Opus {
    library: libloading::Library,
    state: *mut c_void,
    encoder: bool,
}
unsafe impl Send for Opus {}
impl Opus {
    fn open(encoder: bool) -> crate::Result<Self> {
        let library = unsafe { libloading::Library::new("libopus.so.0") }?;
        let mut error = 0;
        let state = unsafe {
            if encoder {
                let create: libloading::Symbol<
                    unsafe extern "C" fn(i32, i32, i32, *mut i32) -> *mut c_void,
                > = library.get(b"opus_encoder_create\0")?;
                create(16000, 1, 2048, &mut error)
            } else {
                let create: libloading::Symbol<
                    unsafe extern "C" fn(i32, i32, *mut i32) -> *mut c_void,
                > = library.get(b"opus_decoder_create\0")?;
                create(16000, 1, &mut error)
            }
        };
        if error != 0 || state.is_null() {
            return Err("Native Opus unavailable".into());
        }
        Ok(Self {
            library,
            state,
            encoder,
        })
    }
    fn encode(&mut self, pcm: &[u8]) -> crate::Result<Vec<u8>> {
        let mut samples = Vec::with_capacity(320);
        for bytes in pcm.as_chunks::<2>().0 {
            let sample = i16::from_le_bytes([bytes[0], bytes[1]]);
            samples.push(sample);
        }
        samples.resize(320, 0);
        samples.truncate(320);
        let mut output = vec![0; 4000];
        let size = unsafe {
            let encode: libloading::Symbol<
                unsafe extern "C" fn(*mut c_void, *const i16, i32, *mut u8, i32) -> i32,
            > = self.library.get(b"opus_encode\0")?;
            encode(self.state, samples.as_ptr(), 320, output.as_mut_ptr(), 4000)
        };
        if size < 0 {
            return Err("Opus encode failed".into());
        }
        output.truncate(size as usize);
        Ok(output)
    }
    fn decode(&mut self, packet: &[u8]) -> crate::Result<Vec<u8>> {
        if packet.is_empty() || packet.len() > 4096 {
            return Err("Invalid Opus packet".into());
        }
        let mut samples = vec![0i16; 1920];
        let size = unsafe {
            let decode: libloading::Symbol<
                unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut i16, i32, i32) -> i32,
            > = self.library.get(b"opus_decode\0")?;
            decode(
                self.state,
                packet.as_ptr(),
                packet.len() as i32,
                samples.as_mut_ptr(),
                1920,
                0,
            )
        };
        if size < 0 {
            return Err("Opus decode failed".into());
        }
        let mut pcm = Vec::new();
        for sample in &samples[..size as usize] {
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
        Ok(pcm)
    }
}
impl Drop for Opus {
    fn drop(&mut self) {
        unsafe {
            let symbol = if self.encoder {
                b"opus_encoder_destroy\0".as_slice()
            } else {
                b"opus_decoder_destroy\0".as_slice()
            };
            if let Ok(destroy) = self
                .library
                .get::<unsafe extern "C" fn(*mut c_void)>(symbol)
            {
                destroy(self.state);
            }
        }
    }
}

pub struct MediaSession {
    peer: Option<Arc<RTCPeerConnection>>,
    session: Option<String>,
    audio: Option<mpsc::Sender<(Instant, Vec<u8>)>>,
    video: Option<mpsc::Sender<(Instant, Vec<u8>)>>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    authority: Authority,
    signaling: Signaling,
    allowed_urls: Vec<String>,
    play: Playback,
    active: Arc<std::sync::atomic::AtomicBool>,
    relay_only: bool,
}
impl MediaSession {
    pub fn new(
        gateway: Arc<dyn GatewayPort>,
        authority: Authority,
        allowed_urls: Vec<String>,
        play: Playback,
    ) -> Self {
        let signaling: Signaling = Arc::new(move |description| {
            let gateway = gateway.clone();
            Box::pin(async move {
                gateway.command(Command::TalkAnswer(description)).await?;
                Ok(())
            })
        });
        Self::with_signaling(signaling, authority, allowed_urls, play)
    }
    fn with_signaling(
        signaling: Signaling,
        authority: Authority,
        allowed_urls: Vec<String>,
        play: Playback,
    ) -> Self {
        Self {
            peer: None,
            session: None,
            audio: None,
            video: None,
            tasks: vec![],
            authority,
            signaling,
            allowed_urls,
            play,
            active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            relay_only: false,
        }
    }
    fn current_authority(&self) -> Authority {
        let authority = Arc::clone(&self.authority);
        let active = Arc::clone(&self.active);
        Arc::new(move |session, video| {
            active.load(std::sync::atomic::Ordering::Acquire) && authority(session, video)
        })
    }
    pub async fn close(&mut self) {
        self.active
            .store(false, std::sync::atomic::Ordering::Release);
        self.session = None;
        self.audio = None;
        self.video = None;
        if let Some(peer) = self.peer.take() {
            let _ = peer.close().await;
        }
        for mut task in self.tasks.drain(..) {
            if tokio::time::timeout(Duration::from_secs(1), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
    }
    pub fn send(&self, pcm: Vec<u8>) -> crate::Result<()> {
        if pcm.is_empty() || pcm.len() > 4096 || !pcm.len().is_multiple_of(2) {
            return Err("Invalid microphone audio".into());
        }
        if let (Some(sender), Some(session)) = (&self.audio, &self.session) {
            if (self.authority)(session, false) {
                let _ = sender.try_send((Instant::now(), pcm));
            }
        }
        Ok(())
    }
    pub fn send_video(&self, jpeg: Vec<u8>) -> crate::Result<()> {
        super::camera::validate_jpeg(&jpeg)?;
        if let (Some(sender), Some(session)) = (&self.video, &self.session) {
            if (self.authority)(session, true) {
                let _ = sender.try_send((Instant::now(), jpeg));
            }
        }
        Ok(())
    }
    pub async fn update(&mut self, offer: Option<wire::TalkDescription>) -> crate::Result<()> {
        let Some(offer) = offer else {
            self.close().await;
            return Ok(());
        };
        if self.session.as_deref() == Some(&offer.session)
            && self.active.load(std::sync::atomic::Ordering::Acquire)
            && (self.authority)(&offer.session,offer.video)
            && self.video.is_some()==offer.video
            && self.peer.as_ref().is_some_and(|peer|!matches!(peer.connection_state(),webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Failed|webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Closed)) {
            return Ok(());
        }
        self.close().await;
        let result = self.open(offer).await;
        if result.is_err() {
            self.close().await;
        }
        result
    }
    async fn open(&mut self, offer: wire::TalkDescription) -> crate::Result<()> {
        if offer.session.is_empty()
            || offer.session.len() > 128
            || !(self.authority)(&offer.session, offer.video)
        {
            return Err("Unauthorized media offer".into());
        }
        self.active = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let ice = ice_servers(&offer.ice_servers, &self.allowed_urls)?;
        let mut engine = MediaEngine::default();
        engine.register_default_codecs()?;
        let peer = Arc::new(
            APIBuilder::new()
                .with_media_engine(engine)
                .build()
                .new_peer_connection(RTCConfiguration {
                    ice_servers: ice,
                    ice_transport_policy:if self.relay_only{webrtc::peer_connection::policy::ice_transport_policy::RTCIceTransportPolicy::Relay}else{webrtc::peer_connection::policy::ice_transport_policy::RTCIceTransportPolicy::All},
                    ..Default::default()
                })
                .await?,
        );
        self.peer = Some(Arc::clone(&peer));
        let track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: "audio/opus".into(),
                clock_rate: 48000,
                channels: 1,
                ..Default::default()
            },
            "microphone".into(),
            "buddy".into(),
        ));
        let sender = peer
            .add_track(track.clone() as Arc<dyn TrackLocal + Send + Sync>)
            .await?;
        self.tasks.push(tokio::spawn(async move {
            let mut data = [0; 1500];
            while sender.read(&mut data).await.is_ok() {}
        }));
        let (tx, mut rx) = mpsc::channel::<(Instant, Vec<u8>)>(4);
        self.audio = Some(tx);
        let session = offer.session.clone();
        let auth = self.current_authority();
        let mut encoder = Opus::open(true)?;
        self.tasks.push(tokio::spawn(async move {
            let mut ticks = tokio::time::interval(Duration::from_millis(20));
            let mut buffered = Vec::new();
            loop {
                ticks.tick().await;
                if !auth(&session, false) {
                    break;
                }
                while let Ok((time, pcm)) = rx.try_recv() {
                    if time.elapsed() < Duration::from_millis(250) {
                        buffered.extend(pcm);
                    }
                }
                let mut pcm = vec![0; 640];
                let size = buffered.len().min(640);
                pcm[..size].copy_from_slice(&buffered[..size]);
                buffered.drain(..size);
                if buffered.len() > 4096 {
                    buffered.clear();
                }
                let Ok(data) = encoder.encode(&pcm) else {
                    break;
                };
                if track
                    .write_sample(&Sample {
                        data: data.into(),
                        duration: Duration::from_millis(20),
                        ..Default::default()
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }));
        let auth = self.current_authority();
        let session = offer.session.clone();
        let play = Arc::clone(&self.play);
        let remote_peer = Arc::downgrade(&peer);
        let remote_active = Arc::clone(&self.active);
        peer.on_track(Box::new(move |track: Arc<TrackRemote>, _, _| {
            let auth = Arc::clone(&auth);
            let session = session.clone();
            let play = Arc::clone(&play);
            let remote_peer = remote_peer.clone();
            let remote_active = Arc::clone(&remote_active);
            Box::pin(async move {
                tokio::spawn(async move {
                    if track.kind() != RTPCodecType::Audio
                        || track.codec().capability.mime_type.to_lowercase() != "audio/opus"
                    {
                        return;
                    }
                    let Ok(mut decoder) = Opus::open(false) else {
                        return;
                    };
                    while auth(&session, false) {
                        let Ok((packet, _)) = track.read_rtp().await else {
                            break;
                        };
                        if !auth(&session, false) {
                            break;
                        }
                        let Ok(pcm) = decoder.decode(&packet.payload) else {
                            break;
                        };
                        for chunk in pcm.chunks(4096) {
                            if !auth(&session, false) {
                                return;
                            }
                            play(&session, chunk.to_vec());
                        }
                    }
                    remote_active.store(false, std::sync::atomic::Ordering::Release);
                    if let Some(peer) = remote_peer.upgrade() {
                        let _ = peer.close().await;
                    }
                });
            })
        }));
        if offer.video {
            let track = Arc::new(TrackLocalStaticSample::new(
                RTCRtpCodecCapability {
                    mime_type: "video/VP8".into(),
                    clock_rate: 90000,
                    ..Default::default()
                },
                "camera".into(),
                "buddy".into(),
            ));
            let sender = peer
                .add_track(track.clone() as Arc<dyn TrackLocal + Send + Sync>)
                .await?;
            self.tasks.push(tokio::spawn(async move {
                let mut data = [0; 1500];
                while sender.read(&mut data).await.is_ok() {}
            }));
            let (tx, rx) = mpsc::channel(2);
            self.video = Some(tx);
            let auth = self.current_authority();
            let session = offer.session.clone();
            self.tasks.push(tokio::spawn(async move {
                super::camera::encode_video(rx, track, session, auth).await;
            }));
        }
        peer.set_remote_description(RTCSessionDescription::offer(offer.sdp)?)
            .await?;
        let answer = peer.create_answer(None).await?;
        let mut gathering = peer.gathering_complete_promise().await;
        peer.set_local_description(answer).await?;
        tokio::time::timeout(Duration::from_secs(5), gathering.recv()).await?;
        if !(self.authority)(&offer.session, offer.video) {
            peer.close().await?;
            return Err("Media authority revoked".into());
        }
        let description = peer
            .local_description()
            .await
            .ok_or("Missing media answer")?;
        (self.signaling)(wire::TalkDescription {
            session: offer.session.clone(),
            sdp: description.sdp,
            video: false,
            ice_servers: vec![],
        })
        .await?;
        self.session = Some(offer.session.clone());
        self.peer = Some(Arc::clone(&peer));
        let auth = self.current_authority();
        self.tasks.push(tokio::spawn(async move{loop{tokio::time::sleep(Duration::from_millis(100)).await;if !auth(&offer.session,offer.video)||matches!(peer.connection_state(),webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Failed|webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Closed){let _=peer.close().await;break;}}}));
        Ok(())
    }
}
fn ice_servers(
    values: &[wire::MediaIceServer],
    allowed: &[String],
) -> crate::Result<Vec<RTCIceServer>> {
    if values.len() > 1 {
        return Err("Invalid media relay".into());
    }
    values
        .iter()
        .map(|value| {
            let printable = |s: &str, max| {
                !s.is_empty() && s.len() <= max && s.bytes().all(|b| (0x21..=0x7e).contains(&b))
            };
            if value.urls.is_empty()
                || value.urls.len() > 4
                || !printable(&value.username, 256)
                || !printable(&value.credential, 1024)
                || value.urls.iter().enumerate().any(|(i, u)| {
                    u.len() > 512
                        || !(u.starts_with("turn:") || u.starts_with("turns:"))
                        || !allowed.contains(u)
                        || value.urls[..i].contains(u)
                })
            {
                return Err("Invalid media relay".into());
            }
            Ok(RTCIceServer {
                urls: value.urls.clone(),
                username: value.username.clone(),
                credential: value.credential.clone(),
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "../../tests/linux/media.rs"]
mod tests;
