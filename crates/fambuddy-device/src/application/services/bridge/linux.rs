use crate::adapters::linux::{audio::LivePlayer, gateway::snapshot, media::MediaSession};
mod enroll;
mod screen;
use crate::{
    application::{
        ports::{
            display::{ScreenPreferencesRepository, VolumeControl},
            network::NetworkControl,
            runtime::{Notice, Playback},
        },
        services::{
            actions::{Actions, Context},
            bridge::Bridge,
            display::DisplaySession,
            reading::{self, Delivery, Gate, Reading},
            updates::UpdateAgent,
        },
    },
    domain::{
        configuration::Configuration,
        display::{ScreenControl, ScreenPreferences},
        network::{JoinFailure, NetworkStatus, WifiJoin, WifiNetwork},
        pairing::{envelope, qr_png, SetupDisplay, SetupFailure, SetupKind, SetupRequest},
    },
};
use fambuddy::{
    domain::actions::{self, Intent, ReadingTask},
    grpc::{self as wire, device_command_request::Command},
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub struct Agent {
    pub config: Configuration,
    pub bridge: Mutex<Bridge>,
    pub gateway: Arc<dyn crate::application::ports::runtime::gateway::GatewayPort>,
    pub display: Mutex<DisplaySession>,
    pending: Mutex<VecDeque<Playback>>,
    worker: Mutex<bool>,
    handle: tokio::runtime::Handle,
    pub(crate) media: Mutex<Option<Arc<tokio::sync::Mutex<MediaSession>>>>,
    pub(crate) player: Mutex<LivePlayer>,
    status: Arc<dyn crate::application::ports::status::StatusRepository>,
    speech: Arc<dyn crate::application::ports::runtime::SpeechOutput>,
    screen: Mutex<ScreenPreferences>,
    screen_store: Arc<dyn ScreenPreferencesRepository>,
    volume: Arc<dyn VolumeControl>,
    /// The latest live-view frame, shown on the Buddy's screen while a parent watches.
    preview: Mutex<Option<(Vec<u8>, Instant)>>,
    network: Arc<dyn NetworkControl>,
    /// Refreshed in the background so screen polls never wait on the network manager.
    network_status: Mutex<NetworkStatus>,
    /// Reports the root updater's status and asks it to install when allowed and idle.
    updates: Mutex<UpdateAgent>,
    /// Basic actions done by voice without AI, and their timers (in memory only).
    actions: Mutex<Actions>,
    /// Reading a page held up to the camera: at most one at a time.
    reading: Mutex<Reading>,
    /// The screen as the hub last sent it, with a parent's change waiting for it.
    screen_status: Mutex<Option<wire::ScreenStatus>>,
    /// The parent's screen change this agent already applied.
    screen_applied: Mutex<Option<String>>,
    /// A parent's latest request to enroll a voice, as the hub last sent it.
    enrollment: Mutex<Option<wire::VoiceEnrollment>>,
    /// The enrollment steps already taken, each once per request.
    enroll_answers: Mutex<enroll::Answers>,
}

/// How often the screen's Wi-Fi and internet status is refreshed.
const NETWORK_REFRESH: Duration = Duration::from_secs(5);

/// A live-view frame older than this is not shown on the screen.
const PREVIEW_FRESHNESS: Duration = Duration::from_secs(2);

/// How often the updater's status is read and reported.
const UPDATE_REFRESH: Duration = Duration::from_secs(5);
/// How often a parent's screen change is looked for and the screen reported.
const SCREEN_REFRESH: Duration = Duration::from_secs(2);

/// How often finished timers are looked for.
const TIMER_TICK: Duration = Duration::from_millis(250);

/// The longest a basic action's reply may take to say.
const ACTION_SPEECH: Duration = Duration::from_secs(15);

/// The longest text the capture process may return for a reading, in bytes; it is
/// cleaned and cut to `reading::MAX_READING_BYTES` here again.
const MAX_READING_TEXT: usize = 4096;

/// What happens once a fixed reply was said, before the speaker is released.
type AfterSpeech = Box<dyn FnOnce(&Arc<Agent>) + Send>;
impl Agent {
    pub fn new(
        config: Configuration,
        gateway: impl crate::application::ports::runtime::gateway::GatewayPort + 'static,
    ) -> Arc<Self> {
        // systemd's StateDirectory= is the agent's only writable place under ProtectSystem=strict.
        let directory = std::env::var_os("STATE_DIRECTORY")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| config.credential_file.with_file_name(""));
        let store =
            crate::repositories::screen::FileScreenPreferences::new(directory.join("screen.json"));
        Self::with_screen(
            config,
            gateway,
            Arc::new(store),
            Arc::new(crate::adapters::linux::volume::SoftwareVolume),
            Arc::new(crate::adapters::linux::network::Nmcli::default()),
        )
    }
    /// Restores what the screen last set: a screen mute, and the volume it chose.
    pub fn with_screen(
        config: Configuration,
        gateway: impl crate::application::ports::runtime::gateway::GatewayPort + 'static,
        screen_store: Arc<dyn ScreenPreferencesRepository>,
        volume: Arc<dyn VolumeControl>,
        network: Arc<dyn NetworkControl>,
    ) -> Arc<Self> {
        let gateway: Arc<dyn crate::application::ports::runtime::gateway::GatewayPort> =
            Arc::new(gateway);
        let handle = tokio::runtime::Handle::current();
        let mut screen = screen_store
            .load()
            .ok()
            .flatten()
            .unwrap_or(ScreenPreferences {
                volume: None,
                muted: false,
                theme: crate::domain::display::Theme::Light,
            });
        match screen.volume {
            Some(level) if volume.set(level).is_ok() => {}
            // Without a saved level, show the speaker's current one.
            _ => screen.volume = volume.get().ok(),
        }
        let mut bridge = Bridge::new(config.voice_feedback);
        // Only a screen can lift a screen mute, so without one it is not restored.
        bridge.screen_muted = screen.muted && config.display_enabled;
        Arc::new(Self {
            bridge: Mutex::new(bridge),
            display: Mutex::new(DisplaySession::new(config.display_enabled, Instant::now())),
            config,
            gateway: gateway.clone(),
            pending: Mutex::new(VecDeque::new()),
            worker: Mutex::new(false),
            handle: handle.clone(),
            media: Mutex::new(None),
            player: Mutex::new(LivePlayer::default()),
            status: Arc::new(crate::repositories::status::FileStatusRepository),
            speech: Arc::new(crate::adapters::linux::voice::DeviceSpeech { gateway, handle }),
            screen: Mutex::new(screen),
            screen_store,
            volume,
            preview: Mutex::new(None),
            network,
            network_status: Mutex::new(NetworkStatus::default()),
            updates: Mutex::new(UpdateAgent::default()),
            actions: Mutex::new(Actions::default()),
            reading: Mutex::new(Reading::default()),
            screen_status: Mutex::new(None),
            screen_applied: Mutex::new(None),
            enrollment: Mutex::new(None),
            enroll_answers: Mutex::new(enroll::Answers::default()),
        })
    }
    /// Keeps the screen's Wi-Fi status current while the agent runs.
    pub fn watch_network(self: &Arc<Self>) {
        let agent = Arc::downgrade(self);
        std::thread::spawn(move || {
            while let Some(agent) = agent.upgrade() {
                agent.refresh_network();
                drop(agent);
                std::thread::sleep(NETWORK_REFRESH);
            }
        });
    }
    pub fn refresh_network(&self) {
        let status = self.network.status().unwrap_or_default();
        *self.network_status.lock().expect("Network poisoned") = status;
    }
    /// Keeps the hub told what the root updater saw, and asks for installs, while the
    /// agent runs.
    pub fn watch_updates(self: &Arc<Self>) {
        let agent = Arc::downgrade(self);
        std::thread::spawn(move || {
            while let Some(agent) = agent.upgrade() {
                let _ = agent.refresh_updates(Instant::now());
                drop(agent);
                std::thread::sleep(UPDATE_REFRESH);
            }
        });
    }
    /// Applies a parent's screen and sound change and reports the screen, while the
    /// agent runs.
    pub fn watch_screen(self: &Arc<Self>) {
        let agent = Arc::downgrade(self);
        std::thread::spawn(move || {
            while let Some(agent) = agent.upgrade() {
                let _ = agent.refresh_screen(Instant::now());
                drop(agent);
                std::thread::sleep(SCREEN_REFRESH);
            }
        });
    }
    fn screen_now(&self) -> crate::Result<screen::Now> {
        let prefs = *self.screen.lock().map_err(|_| "Screen poisoned")?;
        Ok(screen::Now {
            volume: prefs
                .volume
                .unwrap_or_else(|| self.volume.get().unwrap_or(crate::domain::volume::FULL)),
            theme: prefs.theme,
            muted: prefs.muted,
        })
    }
    /// One look: apply a waiting parent change like a tap, and report the screen when the
    /// hub has something else.
    pub fn refresh_screen(&self, now: Instant) -> crate::Result<()> {
        if !self
            .bridge
            .lock()
            .map_err(|_| "Bridge poisoned")?
            .fresh(now)
        {
            return Ok(());
        }
        let status = self
            .screen_status
            .lock()
            .map_err(|_| "Screen status poisoned")?
            .clone();
        let applied = self
            .screen_applied
            .lock()
            .map_err(|_| "Screen status poisoned")?
            .clone();
        let step = screen::step(status.as_ref(), applied.as_deref(), self.screen_now()?);
        for control in step.controls {
            self.screen_control(control)?;
        }
        // Recorded as soon as it is applied: a report that fails must not let a later pass
        // apply it again over a newer tap on the screen.
        if let Some(request) = &step.request {
            *self
                .screen_applied
                .lock()
                .map_err(|_| "Screen status poisoned")? = Some(request.clone());
        }
        if !step.report {
            return Ok(());
        }
        let now = self.screen_now()?;
        self.handle.block_on(
            self.gateway
                .command(Command::ReportScreen(wire::ReportScreen {
                    request: step.request.unwrap_or_default(),
                    volume: now.volume.into(),
                    theme: screen::theme_code(now.theme),
                    muted: now.muted,
                })),
        )?;
        Ok(())
    }
    /// Talking, speaking, a live talk or view, or an answer on its way.
    fn busy(&self) -> bool {
        // One lock at a time: the speech worker takes these in its own order.
        let working = *self.worker.lock().expect("Worker poisoned");
        let queued = !self.pending.lock().expect("Queue poisoned").is_empty();
        let bridge = self.bridge.lock().expect("Bridge poisoned");
        working
            || queued
            || bridge.speaking
            || bridge.talk.is_some()
            || bridge.camera_session.is_some()
            || bridge.authorized_playback.is_some()
    }
    /// A wake word or a question restarts the quiet period before an update.
    /// The updater is told at once if it was told the Buddy is idle.
    fn activity(&self, now: Instant) {
        let interrupted = {
            let mut updates = self.updates.lock().expect("Updates poisoned");
            updates.idle(true, now);
            updates.interrupted()
        };
        if let (Some(request), Some(path)) = (interrupted, &self.config.update_request_file) {
            if self.status.update_request(path, &request).is_ok() {
                self.updates
                    .lock()
                    .expect("Updates poisoned")
                    .written(request);
            }
        }
    }
    /// One look at the updater's status: report it if the hub has something else, and
    /// leave the request the parent's settings call for.
    pub fn refresh_updates(&self, now: Instant) -> crate::Result<()> {
        let Some(status_file) = &self.config.update_status_file else {
            return Ok(());
        };
        let status = self.status.update_status(status_file).ok().flatten();
        let busy = self.busy();
        let (settings, fresh) = {
            let bridge = self.bridge.lock().map_err(|_| "Bridge poisoned")?;
            (bridge.settings.updates.clone(), bridge.fresh(now))
        };
        if !fresh {
            return Ok(());
        }
        let step = {
            let mut updates = self.updates.lock().map_err(|_| "Updates poisoned")?;
            let idle = updates.idle(busy, now);
            updates.step(&settings, status.as_ref(), idle)
        };
        if let Some(report) = step.report {
            self.handle
                .block_on(self.gateway.command(Command::ReportVersions(
                    crate::adapters::linux::gateway::report(report),
                )))?;
        }
        if let (Some(request), Some(path)) = (step.request, &self.config.update_request_file) {
            self.status.update_request(path, &request)?;
            self.updates
                .lock()
                .map_err(|_| "Updates poisoned")?
                .written(request);
        }
        Ok(())
    }
    pub fn wifi_scan(&self) -> crate::Result<Vec<WifiNetwork>> {
        self.network.scan()
    }
    /// Joins a network once the hub accepts the PIN entered on the screen.
    pub fn wifi_join(&self, join: WifiJoin) -> Result<(), JoinFailure> {
        let checked =
            self.handle.block_on(
                self.gateway
                    .command(Command::VerifyScreenPin(wire::ScreenPin {
                        pin: join.pin.clone(),
                    })),
            );
        if let Err(error) = checked {
            return Err(
                match error
                    .downcast_ref::<tonic::Status>()
                    .map(tonic::Status::code)
                {
                    Some(tonic::Code::ResourceExhausted) => JoinFailure::Locked,
                    Some(tonic::Code::PermissionDenied) => JoinFailure::Pin,
                    _ => JoinFailure::Failed,
                },
            );
        }
        self.network
            .join(&join.ssid, join.password.as_deref())
            .map_err(|_| JoinFailure::Failed)?;
        self.refresh_network();
        Ok(())
    }
    /// A one-use setup code for a parent standing at the screen, as the QR they scan.
    ///
    /// The hub mints it behind the screen PIN, this encodes it into the QR, and then
    /// drops it: nothing here keeps the code, so the only copy that outlives the call is
    /// the one a parent is looking at.
    pub fn setup_code(&self, request: SetupRequest) -> Result<SetupDisplay, SetupFailure> {
        let scope = match request.kind() {
            SetupKind::Lan => wire::SetupScope::Lan,
            SetupKind::Relay => wire::SetupScope::Relay,
        };
        let minted = self
            .handle
            .block_on(self.gateway.mint_setup_code(wire::MintSetupCodeRequest {
                pin: request.pin().to_owned(),
                scope: scope as i32,
            }))
            .map_err(|error| crate::adapters::linux::gateway::setup_refusal(&error))?;
        // Where the device cannot say where it is, the QR carries no address and the
        // parent's app discovers or is told one: a wrong address is worse than none.
        let hostname = self.network.hostname().ok();
        let envelope = envelope(
            request.kind(),
            minted.code,
            hostname.as_deref(),
            url::Url::parse(&self.config.gateway)
                .ok()
                .and_then(|url| url.port_or_known_default()),
            &minted.fingerprint,
        );
        Ok(SetupDisplay {
            image: qr_png(&envelope.encode()?)?,
            expires_at: minted.expires_at_ms,
        })
    }

    /// The screen's controls. Unmuting clears only a mute made at the screen.
    pub fn screen_control(&self, control: ScreenControl) -> crate::Result<()> {
        let mut screen = self.screen.lock().map_err(|_| "Screen poisoned")?;
        let mut next = *screen;
        match control {
            ScreenControl::Mute | ScreenControl::Unmute => {
                next.muted = control == ScreenControl::Mute;
                self.screen_store.save(&next)?;
                self.bridge
                    .lock()
                    .map_err(|_| "Bridge poisoned")?
                    .screen_muted = next.muted;
                if next.muted {
                    self.player.lock().map_err(|_| "Player poisoned")?.stop();
                }
            }
            ScreenControl::Theme(theme) => {
                next.theme = theme;
                self.screen_store.save(&next)?;
            }
            ScreenControl::Volume(level) => {
                if level > 100 {
                    return Err("Volume must be 0 to 100".into());
                }
                self.volume.set(level)?;
                next.volume = Some(level);
                self.screen_store.save(&next)?;
            }
        }
        *screen = next;
        drop(screen);
        let _ = self.indicator();
        Ok(())
    }
    /// The live-view frame a parent is watching, while they watch.
    pub fn display_preview(&self) -> Option<Vec<u8>> {
        let bridge = self.bridge.lock().ok()?;
        let now = Instant::now();
        if !self.config.display_enabled
            || !bridge.capture_allowed(now)
            || !bridge.settings.camera_enabled
            || bridge.camera_session.is_none()
        {
            return None;
        }
        drop(bridge);
        let preview = self.preview.lock().ok()?;
        preview
            .as_ref()
            .filter(|(_, at)| now.saturating_duration_since(*at) < PREVIEW_FRESHNESS)
            .map(|(jpeg, _)| jpeg.clone())
    }
    pub fn fail_closed(&self) {
        self.bridge
            .lock()
            .expect("Bridge mutex poisoned")
            .fail_closed();
        self.player.lock().expect("Player poisoned").stop();
        self.display.lock().expect("Display poisoned").clear(
            crate::domain::display::DisplayState::Offline,
            Instant::now(),
        );
        *self.preview.lock().expect("Preview poisoned") = None;
        self.reading.lock().expect("Reading poisoned").cancel();
        let _ = self.indicator();
    }
    pub fn media_authorized(&self, session: &str, video: bool) -> bool {
        let bridge = self.bridge.lock().expect("Bridge poisoned");
        bridge.capture_allowed(Instant::now())
            && bridge.talk.as_deref() == Some(session)
            && (!video
                || (bridge.settings.camera_enabled
                    && bridge.camera_session.as_deref() == Some(session)))
    }
    pub fn play_live(&self, session: &str, pcm: Vec<u8>) {
        let bridge = self.bridge.lock().expect("Bridge poisoned");
        let failed = bridge.capture_allowed(Instant::now())
            && bridge.talk.as_deref() == Some(session)
            && self
                .player
                .lock()
                .expect("Player poisoned")
                .play(&self.config, &pcm)
                .is_err();
        drop(bridge);
        if failed {
            self.fail_closed();
        }
    }
    pub fn configure_media(self: &Arc<Self>) -> crate::Result<()> {
        if !self.config.webrtc {
            return Ok(());
        }
        let weak = Arc::downgrade(self);
        let authority = Arc::new(move |session: &str, video: bool| {
            weak.upgrade()
                .is_some_and(|agent| agent.media_authorized(session, video))
        });
        let weak = Arc::downgrade(self);
        let play = Arc::new(move |session: &str, pcm: Vec<u8>| {
            if let Some(agent) = weak.upgrade() {
                agent.play_live(session, pcm);
            }
        });
        *self.media.lock().map_err(|_| "Media poisoned")? =
            Some(Arc::new(tokio::sync::Mutex::new(MediaSession::new(
                self.gateway.clone(),
                authority,
                self.config.turn_urls.clone(),
                play,
            ))));
        Ok(())
    }
    fn indicator(&self) -> crate::Result<()> {
        let Some(path) = &self.config.indicator_file else {
            return Ok(());
        };
        let b = self.bridge.lock().map_err(|_| "Bridge poisoned")?;
        let state = if !b.fresh(Instant::now()) {
            "offline-muted"
        } else if b.speaking {
            "speaking"
        } else if b.muted() {
            "muted"
        } else if b.camera_session.is_some() {
            "live-view"
        } else if b.talk.is_some() {
            "live-talk"
        } else if self
            .reading
            .lock()
            .map_err(|_| "Reading poisoned")?
            .active()
        {
            "reading"
        } else {
            "local-listening"
        };
        self.status.indicator(path, state)
    }
    fn notice(self: &Arc<Self>, notice: Notice) -> bool {
        // Leave one second for the two bounded child reapers within the eight-second notice budget.
        let deadline = Instant::now() + Duration::from_secs(7);
        let playback = self.speech.speak(
            &self.config,
            crate::application::ports::voice::Spoken::Notice(notice),
            deadline,
            &|| {
                let pending = self
                    .pending
                    .lock()
                    .expect("Pending mutex poisoned")
                    .is_empty();
                pending
                    && self
                        .bridge
                        .lock()
                        .expect("Bridge mutex poisoned")
                        .notice_allowed(notice, Instant::now())
            },
            &|| {
                if self
                    .bridge
                    .lock()
                    .expect("Bridge poisoned")
                    .notice_allowed(notice, Instant::now())
                {
                    self.display
                        .lock()
                        .expect("Display poisoned")
                        .speech_started(notice.phrase(), notice == Notice::Paired, Instant::now());
                }
            },
        );
        if playback.is_err() {
            self.fail_closed();
        }
        let result = playback.unwrap_or(false);
        self.finish_speech();
        result
    }
    pub fn receive(self: &Arc<Self>, output: wire::GatewayOutput) -> crate::Result<()> {
        self.receive_at(output, Instant::now())
    }
    pub fn receive_at(
        self: &Arc<Self>,
        output: wire::GatewayOutput,
        seen: Instant,
    ) -> crate::Result<()> {
        let playback = output.playback.clone();
        *self
            .screen_status
            .lock()
            .map_err(|_| "Screen status poisoned")? = output
            .settings
            .first()
            .and_then(|settings| settings.screen.clone());
        *self.enrollment.lock().map_err(|_| "Enrollment poisoned")? = output
            .settings
            .first()
            .and_then(|settings| settings.enrollment.clone());
        let mut worker = self.worker.lock().map_err(|_| "Worker poisoned")?;
        let mut bridge = self.bridge.lock().map_err(|_| "Bridge poisoned")?;
        let previous_talk = bridge.talk.clone();
        let notice = bridge.receive(snapshot(output), seen)?;
        if bridge.muted() || bridge.speaking || bridge.talk != previous_talk {
            self.player.lock().map_err(|_| "Player poisoned")?.stop();
        }
        let launch = if let Some(playback) = playback {
            let playback = Playback {
                turn: playback.turn,
                text: playback.text,
                expires_at: playback.expires_at,
            };
            let mut queue = self.pending.lock().map_err(|_| "Playback queue poisoned")?;
            if !queue.is_empty() {
                bridge.fail_closed();
                return Err("Multiple pending approved claims".into());
            }
            if *worker || bridge.speaking {
                queue.push_back(playback);
                None
            } else {
                *worker = true;
                bridge.speaking = true;
                Some(playback)
            }
        } else {
            None
        };
        drop(bridge);
        drop(worker);
        let status = self.indicator();
        if status.is_err() {
            self.fail_closed();
        }
        self.display_snapshot();
        if let Some(playback) = launch {
            self.launch(playback);
        }
        if let Some(notice) = notice {
            let agent = Arc::clone(self);
            std::thread::spawn(move || {
                agent.notice(notice);
            });
        }
        status
    }
    fn finish_speech(self: &Arc<Self>) {
        let mut worker = self.worker.lock().expect("Worker poisoned");
        let mut bridge = self.bridge.lock().expect("Bridge poisoned");
        let next = self.pending.lock().expect("Queue poisoned").pop_front();
        *worker = next.is_some();
        bridge.speaking = next.is_some();
        drop(bridge);
        drop(worker);
        self.display
            .lock()
            .expect("Display poisoned")
            .speech_finished(Instant::now());
        if self.indicator().is_err() {
            self.fail_closed();
        }
        if let Some(playback) = next {
            self.launch(playback);
        }
    }
    fn launch(self: &Arc<Self>, playback: Playback) {
        let agent = Arc::clone(self);
        std::thread::spawn(move || {
            let expiry = chrono::DateTime::parse_from_rfc3339(&playback.expires_at).ok();
            let deadline = Instant::now() + Duration::from_secs(30);
            let allowed = || {
                let bridge = agent.bridge.lock().expect("Bridge poisoned");
                bridge.fresh(Instant::now())
                    && !bridge.settings.muted
                    && bridge.talk.is_none()
                    && bridge.authorized_playback.as_deref() == Some(playback.turn.as_str())
                    && expiry.is_some_and(|t| chrono::Utc::now() < t)
            };
            if agent
                .speech
                .speak(
                    &agent.config,
                    crate::application::ports::voice::Spoken::Answer {
                        turn: &playback.turn,
                        text: &playback.text,
                    },
                    deadline,
                    &allowed,
                    &|| {
                        if allowed() {
                            agent
                                .display
                                .lock()
                                .expect("Display poisoned")
                                .speech_started(&playback.text, false, Instant::now());
                        }
                    },
                )
                .is_err()
            {
                agent.fail_closed();
            }
            if agent
                .handle
                .block_on(agent.gateway.command(Command::Complete(wire::TurnTarget {
                    turn: playback.turn,
                })))
                .is_err()
            {
                agent.fail_closed();
            }
            agent.finish_speech();
        });
    }
    /// A basic action asked by voice: done at once on the device and answered in its own
    /// voice, without any AI or approval. A new volume is set before the reply, so the
    /// reply is heard at it; a mute after the reply.
    fn act(self: &Arc<Self>, request: &str, intent: Intent) -> crate::Result<Value> {
        let now = Instant::now();
        self.activity(now);
        let context = Context {
            now,
            clock: chrono::Local::now().naive_local(),
            volume: self.volume.get().ok(),
            screen: self.config.display_enabled,
        };
        let mut outcome = self
            .actions
            .lock()
            .map_err(|_| "Actions poisoned")?
            .act(intent, &context);
        let after = match outcome.control {
            Some(ScreenControl::Mute) => Some(ScreenControl::Mute),
            Some(control) => {
                if self.screen_control(control).is_err() {
                    outcome.reply = "I can't change my volume right now.".into();
                }
                None
            }
            None => None,
        };
        self.display
            .lock()
            .map_err(|_| "Display poisoned")?
            .accepted(request, now);
        let reserved = self.reserve_speech();
        self.say(reserved, outcome.reply, after);
        Ok(json!({"ok":true}))
    }
    /// Takes the speaker for a basic action's reply when nothing else holds or awaits it
    /// and speech is allowed: fresh, unmuted, no live talk, no approved answer.
    fn reserve_speech(&self) -> bool {
        let worker = self.worker.lock().expect("Worker poisoned");
        let mut bridge = self.bridge.lock().expect("Bridge poisoned");
        let idle =
            !*worker && !bridge.speaking && self.pending.lock().expect("Queue poisoned").is_empty();
        let reserved = idle
            && bridge.fresh(Instant::now())
            && !bridge.muted()
            && bridge.talk.is_none()
            && bridge.authorized_playback.is_none();
        bridge.speaking |= reserved;
        drop(bridge);
        drop(worker);
        if reserved && self.indicator().is_err() {
            self.fail_closed();
        }
        reserved
    }
    /// A reserved basic-action reply may still be spoken.
    fn action_allowed(&self) -> bool {
        let pending = self.pending.lock().expect("Queue poisoned").is_empty();
        let bridge = self.bridge.lock().expect("Bridge poisoned");
        pending
            && bridge.fresh(Instant::now())
            && bridge.speaking
            && !bridge.muted()
            && bridge.talk.is_none()
            && bridge.authorized_playback.is_none()
    }
    /// Says a basic action's reply in the device's own voice when the speaker was
    /// reserved, shows it to parents as a caption, then applies `then`.
    fn say(self: &Arc<Self>, reserved: bool, reply: String, then: Option<ScreenControl>) {
        self.say_then(
            reserved,
            reply,
            Box::new(move |agent: &Arc<Self>| {
                if let Some(control) = then {
                    let _ = agent.screen_control(control);
                }
            }),
        );
    }
    /// Says a fixed reply like `say`, then does `then` before the speaker is released.
    fn say_then(self: &Arc<Self>, reserved: bool, reply: String, then: AfterSpeech) {
        let agent = Arc::clone(self);
        std::thread::spawn(move || {
            if reserved {
                // Parents see it as a caption; a refusal only means they do not.
                let _ =
                    agent
                        .handle
                        .block_on(agent.gateway.command(Command::ActionSpoken(
                            wire::ActionSpoken {
                                text: reply.clone(),
                            },
                        )));
                let spoken = agent.speech.speak(
                    &agent.config,
                    crate::application::ports::voice::Spoken::Action(&reply),
                    Instant::now() + ACTION_SPEECH,
                    &|| agent.action_allowed(),
                    &|| {
                        if agent.action_allowed() {
                            agent
                                .display
                                .lock()
                                .expect("Display poisoned")
                                .speech_started(&reply, false, Instant::now());
                        }
                    },
                );
                if spoken.is_err() {
                    agent.fail_closed();
                }
            }
            then(&agent);
            if reserved {
                agent.finish_speech();
            }
        });
    }
    /// "Read this" or "help me with this" (`services::reading`): refused with a fixed
    /// sentence without a camera, a license with On-device AI or a parent's permission,
    /// or while another reading runs. Otherwise the cue is said and, once it ends, the
    /// capture process is offered one photo.
    fn read(self: &Arc<Self>, speaker: &str, request: &str, task: ReadingTask) -> Value {
        let now = Instant::now();
        self.activity(now);
        let gate = {
            let bridge = self.bridge.lock().expect("Bridge poisoned");
            Gate {
                camera: self.config.reading,
                licensed: bridge.settings.on_device_ai,
                enabled: bridge.settings.camera_enabled,
            }
        };
        let started = match gate.refusal() {
            Some(refusal) => Err(refusal),
            None => self
                .reading
                .lock()
                .expect("Reading poisoned")
                .start(task, speaker, request, now),
        };
        self.display
            .lock()
            .expect("Display poisoned")
            .accepted(request, now);
        let reserved = self.reserve_speech();
        match started {
            Err(sentence) => self.say(reserved, sentence.into(), None),
            Ok(id) => {
                if self.indicator().is_err() {
                    self.fail_closed();
                }
                self.say_then(
                    reserved,
                    reading::CUE.into(),
                    Box::new(move |agent: &Arc<Self>| {
                        agent
                            .reading
                            .lock()
                            .expect("Reading poisoned")
                            .arm(&id, Instant::now());
                    }),
                );
            }
        }
        json!({"ok":true})
    }
    /// The text the capture process read for a reading request. A page read out, or a
    /// request for help with it, goes to the hub for approval like a question; nothing
    /// readable gets the fixed sentence. Ignored when it is not the request waiting, or
    /// when the FamBuddy was muted, lost authority or had its camera turned off meanwhile.
    fn read_back(self: &Arc<Self>, id: &str, text: &str) -> crate::Result<Value> {
        let now = Instant::now();
        let delivery = self
            .reading
            .lock()
            .map_err(|_| "Reading poisoned")?
            .deliver(id, text, now);
        if self.indicator().is_err() {
            self.fail_closed();
        }
        let allowed = {
            let bridge = self.bridge.lock().map_err(|_| "Bridge poisoned")?;
            bridge.capture_allowed(now) && bridge.settings.camera_enabled && bridge.talk.is_none()
        };
        match delivery {
            Delivery::Stale => {}
            _ if !allowed => {}
            Delivery::Unreadable => {
                let reserved = self.reserve_speech();
                self.say(reserved, reading::UNREADABLE.into(), None);
            }
            Delivery::Read { request, page } => {
                let task = match request.task {
                    ReadingTask::ReadOut => wire::ReadingTask::ReadOut,
                    ReadingTask::Help => wire::ReadingTask::Help,
                };
                let command = Command::Submit(wire::SubmitQuestion {
                    speaker: request.speaker,
                    turn: uuid::Uuid::new_v4().to_string(),
                    session: uuid::Uuid::new_v4().to_string(),
                    text: request.request,
                    reading: Some(wire::CameraReading {
                        task: task as i32,
                        text: page,
                    }),
                });
                if let Err(error) = self.handle.block_on(self.gateway.command(command)) {
                    self.fail_closed();
                    return Err(error);
                }
            }
        }
        Ok(json!({"ok":true}))
    }
    /// Ends a reading nobody answered in time with the fixed sentence.
    pub fn expire_reading(self: &Arc<Self>, now: Instant) {
        if !self.reading.lock().expect("Reading poisoned").expire(now) {
            return;
        }
        if self.indicator().is_err() {
            self.fail_closed();
        }
        let reserved = self.reserve_speech();
        self.say(reserved, reading::UNREADABLE.into(), None);
    }
    /// Rings finished timers and ends unanswered readings while the agent runs.
    pub fn watch_timers(self: &Arc<Self>) {
        let agent = Arc::downgrade(self);
        std::thread::spawn(move || {
            while let Some(agent) = agent.upgrade() {
                let now = Instant::now();
                agent.ring_timers(now);
                agent.expire_reading(now);
                drop(agent);
                std::thread::sleep(TIMER_TICK);
            }
        });
    }
    /// Says "Your 10 minute timer is done" for the next finished timer, when the
    /// FamBuddy may speak now; otherwise the timer waits (`timers::RING_WINDOW`).
    pub fn ring_timers(self: &Arc<Self>, now: Instant) {
        let due = self.actions.lock().expect("Actions poisoned").due(now);
        if !due || !self.reserve_speech() {
            return;
        }
        let ring = self.actions.lock().expect("Actions poisoned").ring(now);
        match ring {
            Some(reply) => self.say(true, reply, None),
            None => self.finish_speech(),
        }
    }
    pub fn display_snapshot(&self) -> crate::domain::display::Snapshot {
        use crate::domain::display::{CameraState, DisplayState, MuteSource};
        let (volume, theme) = {
            let screen = self.screen.lock().expect("Screen poisoned");
            (screen.volume.unwrap_or(0), screen.theme)
        };
        let bridge = self.bridge.lock().expect("Bridge poisoned");
        let mut display = self.display.lock().expect("Display poisoned");
        let now = Instant::now();
        let fresh = bridge.fresh(now);
        display.captions(bridge.settings.captions_enabled);
        if !fresh {
            display.clear(DisplayState::Offline, now);
        } else if bridge.muted() && !(display.active() && display.paired()) {
            display.clear(DisplayState::Muted, now);
        } else if bridge.talk.is_some() {
            display.clear(DisplayState::Live, now);
        }
        let mut snapshot = display.snapshot(now);
        drop(display);
        snapshot.volume = volume;
        snapshot.theme = theme;
        snapshot.mute = if bridge.screen_muted {
            MuteSource::Screen
        } else if fresh && bridge.settings.muted {
            MuteSource::Parent
        } else {
            MuteSource::None
        };
        if fresh {
            snapshot.wake_word = bridge.settings.wake_word.clone();
            snapshot.camera = match (bridge.settings.camera_enabled, &bridge.camera_session) {
                (false, _) => CameraState::Off,
                (true, None) => CameraState::On,
                (true, Some(_)) => CameraState::Watching,
            };
        }
        let pin_set = fresh && bridge.settings.screen_pin_set;
        drop(bridge);
        snapshot.preview =
            snapshot.camera == CameraState::Watching && self.display_preview().is_some();
        let network = self
            .network_status
            .lock()
            .expect("Network poisoned")
            .clone();
        snapshot.network = crate::domain::display::NetworkView {
            ssid: network.ssid,
            internet: network.internet,
            pin_set,
        };
        snapshot
    }
    pub fn capture(self: &Arc<Self>, value: Value) -> crate::Result<Value> {
        let object = value.as_object().ok_or("Capture command must be object")?;
        let action = value["action"].as_str().ok_or("Missing capture action")?;
        let fields: &[&str] = match action {
            "settings" | "voices" => &["action"],
            "wake" => &["action", "speaker"],
            "submit" => &["action", "speaker", "turn", "session", "text"],
            "talk" => &["action", "session", "pcm"],
            "video" => &["action", "session", "jpeg"],
            "reading" => &["action", "request", "text"],
            "enrolling" => &["action", "request"],
            "enrolled" => &["action", "request", "samples"],
            "enroll_failed" => &["action", "request", "reason"],
            _ => return Err("Unknown capture action".into()),
        };
        if object.len() != fields.len() || fields.iter().any(|key| !object.contains_key(*key)) {
            return Err("Unexpected capture fields".into());
        }
        if matches!(action, "enrolling" | "enrolled" | "enroll_failed") {
            return self.enrollment_step(action, &value);
        }
        if action == "settings" {
            let enroll = self.enrollment_offer(Instant::now())?;
            let b = self.bridge.lock().map_err(|_| "Bridge poisoned")?;
            let now = Instant::now();
            let fresh = b.fresh(now);
            let enabled = b.capture_allowed(now);
            // One photo for a reading, offered only while the camera may be used for it.
            let still = if enabled
                && b.settings.camera_enabled
                && b.talk.is_none()
                && self.config.reading
            {
                self.reading
                    .lock()
                    .map_err(|_| "Reading poisoned")?
                    .offer(now)
            } else {
                None
            };
            return Ok(
                json!({"authenticated":fresh,"muted":!fresh||b.muted(),"paused":b.speaking,"wake_word":b.settings.wake_word,"talk":if enabled{b.talk.clone()}else{None},"camera_enabled":enabled&&b.settings.camera_enabled,"camera_session":if enabled&&b.settings.camera_enabled{b.camera_session.clone()}else{None},"still":still,"voice_feedback":self.config.voice_feedback,"display_enabled":self.config.display_enabled,"enroll":enroll}),
            );
        }
        if action == "wake" {
            let speaker = value["speaker"].as_str().ok_or("Invalid speaker")?;
            let accepted = self
                .bridge
                .lock()
                .map_err(|_| "Bridge poisoned")?
                .wake(speaker, Instant::now());
            if !accepted {
                return Ok(json!({"announced":false,"listening":false}));
            }
            self.activity(Instant::now());
            self.display
                .lock()
                .map_err(|_| "Display poisoned")?
                .listening(Instant::now());
            if let Err(error) = self.indicator() {
                self.fail_closed();
                if self.config.voice_feedback {
                    self.finish_speech();
                }
                return Err(error);
            }
            let announced = self.config.voice_feedback && self.notice(Notice::Listening);
            return Ok(
                json!({"announced":announced,"listening":!self.config.voice_feedback&&self.config.display_enabled}),
            );
        }
        if action == "reading" {
            let (Some(id), Some(text)) = (value["request"].as_str(), value["text"].as_str()) else {
                return Err("Invalid capture field".into());
            };
            if text.len() > MAX_READING_TEXT {
                return Err("Reading too long".into());
            }
            return self.read_back(id, text);
        }
        let bridge = self.bridge.lock().map_err(|_| "Bridge poisoned")?;
        if action == "voices" {
            return Ok(if bridge.capture_allowed(Instant::now()) {
                json!({"voices":bridge.voices})
            } else {
                json!({"voices":[]})
            });
        }
        if !bridge.capture_allowed(Instant::now()) {
            return Err("Capture unavailable".into());
        }
        let string = |key: &str| {
            value[key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| crate::Error::from("Invalid capture field"))
        };
        if action == "video" {
            let session = string("session")?;
            if bridge.camera_session.as_ref() != Some(&session) || !bridge.settings.camera_enabled {
                return Err("Camera denied".into());
            }
            use base64::Engine;
            let jpeg = base64::engine::general_purpose::STANDARD.decode(string("jpeg")?)?;
            drop(bridge);
            if self.config.display_enabled
                && jpeg.len() <= crate::domain::display::MAX_PREVIEW_BYTES
            {
                *self.preview.lock().map_err(|_| "Preview poisoned")? =
                    Some((jpeg.clone(), Instant::now()));
            }
            let media = self
                .media
                .lock()
                .map_err(|_| "Media poisoned")?
                .clone()
                .ok_or("Media unavailable")?;
            if let Ok(media) = media.try_lock() {
                media.send_video(jpeg)?;
            }
            return Ok(json!({"ok":true}));
        }
        let command = if action == "submit" {
            let speaker = string("speaker")?;
            let text = string("text")?;
            if bridge.talk.is_some()
                || !bridge.known_speaker(&speaker)
                || text.is_empty()
                || text.len() > 8000
            {
                return Err("Question denied".into());
            }
            // A basic action is done here and never reaches the hub as a question.
            if let Some(intent) = actions::intent(&text) {
                drop(bridge);
                return self.act(&text, intent);
            }
            // A page held up to the camera is read first, and only for an enrolled voice: the
            // camera never turns on for a voice nobody recognized (a TV, a visitor).
            if let Some(task) = actions::reading::task(&text)
                .filter(|_| speaker != crate::application::services::capture::UNRECOGNIZED)
            {
                drop(bridge);
                return Ok(self.read(&speaker, &text, task));
            }
            Command::Submit(wire::SubmitQuestion {
                speaker,
                turn: string("turn")?,
                session: string("session")?,
                text,
                reading: None,
            })
        } else {
            use base64::Engine;
            let session = string("session")?;
            if bridge.talk.as_ref() != Some(&session) {
                return Err("Talk denied".into());
            }
            let pcm = base64::engine::general_purpose::STANDARD.decode(string("pcm")?)?;
            if pcm.is_empty() || pcm.len() > 4096 || !pcm.len().is_multiple_of(2) {
                return Err("Invalid audio".into());
            }
            drop(bridge);
            let media = self
                .media
                .lock()
                .map_err(|_| "Media poisoned")?
                .clone()
                .ok_or("Media unavailable")?;
            if let Ok(media) = media.try_lock() {
                media.send(pcm)?;
            }
            return Ok(json!({"ok":true}));
        };
        drop(bridge);
        if matches!(command, Command::Submit(_)) {
            self.activity(Instant::now());
        }
        let accepted = if let Command::Submit(ref question) = command {
            Some((question.speaker.clone(), question.text.clone()))
        } else {
            None
        };
        if let Err(error) = self.handle.block_on(self.gateway.command(command)) {
            self.fail_closed();
            return Err(error);
        }
        if let Some((speaker, text)) = accepted {
            let bridge = self.bridge.lock().map_err(|_| "Bridge poisoned")?;
            if bridge.capture_allowed(Instant::now()) && bridge.known_speaker(&speaker) {
                self.display
                    .lock()
                    .map_err(|_| "Display poisoned")?
                    .accepted(&text, Instant::now());
            }
        }
        Ok(json!({"ok":true}))
    }
}

impl crate::application::ports::display::DisplayPort for Agent {
    fn snapshot(&self) -> crate::domain::display::Snapshot {
        self.display_snapshot()
    }
    fn preview(&self) -> Option<Vec<u8>> {
        self.display_preview()
    }
    fn control(&self, control: ScreenControl) -> crate::Result<()> {
        self.screen_control(control)
    }
    fn wifi_scan(&self) -> crate::Result<Vec<WifiNetwork>> {
        Agent::wifi_scan(self)
    }
    fn wifi_join(&self, join: WifiJoin) -> Result<(), JoinFailure> {
        Agent::wifi_join(self, join)
    }
    fn setup_code(&self, request: SetupRequest) -> Result<SetupDisplay, SetupFailure> {
        Agent::setup_code(self, request)
    }
}

#[cfg(test)]
#[path = "../../../tests/linux/bridge.rs"]
mod tests;
