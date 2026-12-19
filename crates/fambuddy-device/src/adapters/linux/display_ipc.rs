//! Separate display socket with Linux kernel peer authentication. It serves
//! snapshots and live-view frames, and accepts only the screen's controls
//! (mute, undo a screen mute, volume).
use super::unix::{connect, remaining};
use crate::{
    application::ports::display::DisplayPort,
    domain::{
        display::{DisplayOptions, ScreenControl, Snapshot, MAX_PREVIEW_BYTES, MAX_SNAPSHOT_BYTES},
        network::{JoinFailure, WifiJoin, WifiNetwork},
        pairing::{SetupDisplay, SetupFailure, SetupKind, SetupRequest, MAX_IMAGE_BYTES},
    },
    Result,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    fs,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub type DisplaySource = Arc<dyn DisplayPort>;
/// A base64 frame plus JSON framing.
const MAX_PREVIEW_RESPONSE: usize = MAX_PREVIEW_BYTES / 3 * 4 + 1024;
const MAX_NETWORKS_RESPONSE: usize = 16 * 1024;
/// A base64 QR plus JSON framing.
const MAX_SETUP_RESPONSE: usize = MAX_IMAGE_BYTES / 3 * 4 + 1024;
const READ_WAIT: Duration = Duration::from_millis(500);
/// Scanning asks the radio to look around.
const SCAN_WAIT: Duration = Duration::from_secs(15);
/// Joining waits for the network manager to connect (it gives up after 45 s).
const JOIN_WAIT: Duration = Duration::from_secs(50);
/// Minting waits for the hub's reply, which the gateway call gives up on after 5 s.
const MINT_WAIT: Duration = Duration::from_secs(8);
pub struct DisplayServer {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    path: PathBuf,
    inode: u64,
}
impl DisplayServer {
    pub fn bind(options: &DisplayOptions, source: DisplaySource) -> Result<Self> {
        if !options.enabled {
            return Err("Display is disabled".into());
        }
        let uid = options.uid.ok_or("Display UID required")?;
        let path = options.socket.clone();
        match fs::symlink_metadata(&path) {
            Ok(info) if info.file_type().is_socket() => fs::remove_file(&path)?,
            Ok(_) => return Err("Display path must be a socket".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let listener = UnixListener::bind(&path)?;
        let inode = fs::symlink_metadata(&path)?.ino();
        if let Err(e) = fs::set_permissions(&path, fs::Permissions::from_mode(0o660))
            .and_then(|_| listener.set_nonblocking(true))
        {
            let _ = fs::remove_file(&path);
            return Err(e.into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let shutdown = stop.clone();
        let workers = Arc::new(AtomicUsize::new(0));
        let thread = thread::spawn(move || {
            while !shutdown.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if workers.fetch_add(1, Ordering::AcqRel) >= 4 {
                            workers.fetch_sub(1, Ordering::AcqRel);
                            continue;
                        }
                        let workers = workers.clone();
                        let source = source.clone();
                        thread::spawn(move || {
                            let _ = serve(stream, uid, &source);
                            workers.fetch_sub(1, Ordering::AcqRel);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            stop,
            thread: Some(thread),
            path,
            inode,
        })
    }
}
impl Drop for DisplayServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if fs::symlink_metadata(&self.path)
            .is_ok_and(|m| m.ino() == self.inode && m.file_type().is_socket())
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn peer_uid(stream: &UnixStream) -> Result<u32> {
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a live Unix socket fd and correctly sized writable ucred are supplied.
    if unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    } != 0
        || length as usize != std::mem::size_of::<libc::ucred>()
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(credentials.uid)
}
/// A request the display socket accepts, parsed strictly.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Snapshot,
    Preview,
    Control(ScreenControl),
    WifiScan,
    WifiJoin(WifiJoin),
    SetupCode(SetupRequest),
}
impl Request {
    pub fn parse(line: &[u8]) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_slice(line)?;
        let object = value
            .as_object()
            .ok_or("Display request must be an object")?;
        let action = object.get("action").and_then(|v| v.as_str());
        let request = match (action, object.len()) {
            (Some("snapshot"), 1) => Self::Snapshot,
            (Some("preview"), 1) => Self::Preview,
            (Some("mute"), 1) => Self::Control(ScreenControl::Mute),
            (Some("unmute"), 1) => Self::Control(ScreenControl::Unmute),
            (Some("wifi_scan"), 1) => Self::WifiScan,
            (Some("theme"), 2) => Self::Control(ScreenControl::Theme(
                serde_json::from_value(object.get("theme").cloned().unwrap_or_default())
                    .map_err(|_| "Unknown theme")?,
            )),
            (Some("wifi_join"), 4) => {
                let text = |key: &str| object.get(key).and_then(|v| v.as_str());
                let password = match object.get("password") {
                    Some(serde_json::Value::Null) => None,
                    Some(serde_json::Value::String(password)) => Some(password.as_str()),
                    _ => return Err("Invalid Wi-Fi password".into()),
                };
                Self::WifiJoin(WifiJoin::new(
                    text("ssid").ok_or("Invalid network name")?,
                    password,
                    text("pin").ok_or("Invalid PIN")?,
                )?)
            }
            (Some("setup_code"), 3) => {
                let text = |key: &str| object.get(key).and_then(|v| v.as_str());
                let kind = match text("kind") {
                    Some("lan") => SetupKind::Lan,
                    Some("relay") => SetupKind::Relay,
                    _ => return Err("Unknown setup kind".into()),
                };
                Self::SetupCode(
                    SetupRequest::new(text("pin").ok_or("Invalid PIN")?, kind)
                        .map_err(|_| "Invalid PIN")?,
                )
            }
            (Some("volume"), 2) => {
                let level = object
                    .get("level")
                    .and_then(|v| v.as_u64())
                    .filter(|level| *level <= 100)
                    .ok_or("Volume must be 0 to 100")?;
                Self::Control(ScreenControl::Volume(level as u8))
            }
            _ => return Err("Unknown display request".into()),
        };
        Ok(request)
    }
    fn line(&self) -> String {
        match self {
            Self::Snapshot => r#"{"action":"snapshot"}"#.into(),
            Self::Preview => r#"{"action":"preview"}"#.into(),
            Self::Control(ScreenControl::Mute) => r#"{"action":"mute"}"#.into(),
            Self::Control(ScreenControl::Unmute) => r#"{"action":"unmute"}"#.into(),
            Self::Control(ScreenControl::Volume(level)) => {
                format!(r#"{{"action":"volume","level":{level}}}"#)
            }
            Self::Control(ScreenControl::Theme(theme)) => {
                serde_json::json!({ "action": "theme", "theme": theme }).to_string()
            }
            Self::WifiScan => r#"{"action":"wifi_scan"}"#.into(),
            Self::WifiJoin(join) => serde_json::json!({
                "action": "wifi_join",
                "ssid": join.ssid,
                "password": join.password,
                "pin": join.pin,
            })
            .to_string(),
            Self::SetupCode(request) => serde_json::json!({
                "action": "setup_code",
                "kind": request.kind(),
                "pin": request.pin(),
            })
            .to_string(),
        }
    }
    fn wait(&self) -> Duration {
        match self {
            Self::WifiScan => SCAN_WAIT,
            Self::WifiJoin(_) => JOIN_WAIT,
            // A mint is a round trip to the hub, which may be reconnecting.
            Self::SetupCode(_) => MINT_WAIT,
            _ => READ_WAIT,
        }
    }
}
pub fn serve(mut stream: UnixStream, uid: u32, source: &DisplaySource) -> Result<()> {
    if peer_uid(&stream)? != uid {
        return Err("Display peer denied".into());
    }
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut request = Vec::new();
    let mut chunk = [0u8; 256];
    while request.len() <= 1024 && !request.contains(&b'\n') {
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let count = stream.read(&mut chunk)?;
        if count == 0 {
            break;
        }
        request.extend_from_slice(&chunk[..count]);
    }
    if request.len() > 1024 || !request.ends_with(b"\n") {
        return Err("Display request framing invalid".into());
    }
    let (mut body, limit) = match Request::parse(&request[..request.len() - 1])? {
        Request::Snapshot => (serde_json::to_vec(&source.snapshot())?, MAX_SNAPSHOT_BYTES),
        Request::Preview => {
            let jpeg = source
                .preview()
                .filter(|jpeg| jpeg.len() <= MAX_PREVIEW_BYTES)
                .map(|jpeg| STANDARD.encode(jpeg));
            (
                serde_json::to_vec(&serde_json::json!({ "jpeg": jpeg }))?,
                MAX_PREVIEW_RESPONSE,
            )
        }
        Request::Control(control) => (
            serde_json::to_vec(&serde_json::json!({ "ok": source.control(control).is_ok() }))?,
            1024,
        ),
        Request::WifiScan => (
            serde_json::to_vec(&serde_json::json!({
                "networks": source.wifi_scan().unwrap_or_default(),
            }))?,
            MAX_NETWORKS_RESPONSE,
        ),
        Request::WifiJoin(join) => (
            serde_json::to_vec(&match source.wifi_join(join) {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(reason) => serde_json::json!({ "ok": false, "reason": reason }),
            })?,
            1024,
        ),
        Request::SetupCode(request) => (
            serde_json::to_vec(&match source.setup_code(request) {
                // Base64 because this socket speaks one JSON line, as the preview frame
                // already does; the viewer hands the bytes themselves to the screen.
                Ok(shown) => serde_json::json!({
                    "ok": true,
                    "qr": STANDARD.encode(&shown.image),
                    "expires_at": shown.expires_at,
                }),
                Err(reason) => serde_json::json!({ "ok": false, "reason": reason }),
            })?,
            MAX_SETUP_RESPONSE,
        ),
    };
    body.push(b'\n');
    if body.len() > limit {
        return Err("Display response exceeds limit".into());
    }
    stream.write_all(&body)?;
    Ok(())
}
fn exchange(path: &Path, request: &Request, limit: usize) -> Result<Vec<u8>> {
    let deadline = Instant::now() + request.wait();
    let mut stream = connect(path, deadline)?;
    stream.set_write_timeout(Some(remaining(deadline)?))?;
    stream.write_all(format!("{}\n", request.line()).as_bytes())?;
    let mut body = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let count = stream.read(&mut chunk)?;
        if count == 0 {
            return Err("Incomplete display response".into());
        }
        body.extend_from_slice(&chunk[..count]);
        if body.len() > limit {
            return Err("Display response exceeds limit".into());
        }
        if let Some(end) = body.iter().position(|b| *b == b'\n') {
            if body[end + 1..].iter().any(|b| !b.is_ascii_whitespace()) {
                return Err("Unexpected display response data".into());
            }
            body.truncate(end);
            return Ok(body);
        }
    }
}
pub fn read_snapshot(path: &Path) -> Result<Snapshot> {
    Snapshot::decode(&exchange(path, &Request::Snapshot, MAX_SNAPSHOT_BYTES)?)
}
/// The frame a parent is watching, if any.
pub fn read_preview(path: &Path) -> Result<Option<Vec<u8>>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Preview {
        jpeg: Option<String>,
    }
    let preview: Preview =
        serde_json::from_slice(&exchange(path, &Request::Preview, MAX_PREVIEW_RESPONSE)?)?;
    let Some(jpeg) = preview.jpeg else {
        return Ok(None);
    };
    let jpeg = STANDARD.decode(jpeg)?;
    if jpeg.len() > MAX_PREVIEW_BYTES || !jpeg.starts_with(&[0xff, 0xd8]) {
        return Err("Invalid preview frame".into());
    }
    Ok(Some(jpeg))
}
pub fn send_control(path: &Path, control: ScreenControl) -> Result<()> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reply {
        ok: bool,
    }
    let reply: Reply = serde_json::from_slice(&exchange(path, &Request::Control(control), 1024)?)?;
    if reply.ok {
        Ok(())
    } else {
        Err("The Buddy could not do that".into())
    }
}
/// Nearby Wi-Fi networks.
pub fn wifi_scan(path: &Path) -> Result<Vec<WifiNetwork>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Networks {
        networks: Vec<WifiNetwork>,
    }
    let reply: Networks =
        serde_json::from_slice(&exchange(path, &Request::WifiScan, MAX_NETWORKS_RESPONSE)?)?;
    Ok(reply.networks)
}
/// Asks for a setup code; the inner result says why the Buddy would not give one.
pub fn setup_code(
    path: &Path,
    request: SetupRequest,
) -> Result<std::result::Result<SetupDisplay, SetupFailure>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reply {
        ok: bool,
        reason: Option<SetupFailure>,
        qr: Option<String>,
        expires_at: Option<i64>,
    }
    let reply: Reply = serde_json::from_slice(&exchange(
        path,
        &Request::SetupCode(request),
        MAX_SETUP_RESPONSE,
    )?)?;
    match (reply.ok, reply.reason, reply.qr, reply.expires_at) {
        (true, None, Some(qr), Some(expires_at)) => {
            let image = STANDARD.decode(qr)?;
            // The screen renders this as an image, so it has to be one.
            if image.len() > MAX_IMAGE_BYTES || !image.starts_with(&[0x89, b'P', b'N', b'G']) {
                return Err("Invalid setup QR".into());
            }
            Ok(Ok(SetupDisplay { image, expires_at }))
        }
        (false, Some(reason), None, None) => Ok(Err(reason)),
        _ => Err("Invalid setup reply".into()),
    }
}
/// Joins a network; the inner result says why the Buddy did not join.
pub fn wifi_join(path: &Path, join: WifiJoin) -> Result<std::result::Result<(), JoinFailure>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reply {
        ok: bool,
        reason: Option<JoinFailure>,
    }
    let reply: Reply = serde_json::from_slice(&exchange(path, &Request::WifiJoin(join), 1024)?)?;
    Ok(match (reply.ok, reply.reason) {
        (true, None) => Ok(()),
        (false, Some(reason)) => Err(reason),
        _ => return Err("Invalid Wi-Fi reply".into()),
    })
}
