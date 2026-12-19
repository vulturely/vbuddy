#![cfg(all(feature = "linux", target_os = "linux"))]
use fambuddy_device::{
    adapters::linux::{
        display_ipc::{
            peer_uid, read_preview, read_snapshot, send_control, setup_code, wifi_join, wifi_scan,
            DisplayServer, DisplaySource,
        },
        viewer,
    },
    application::ports::display::DisplayPort,
    domain::{
        display::{
            CameraState, DisplayOptions, DisplayState, Message, MuteSource, Role, ScreenControl,
            Snapshot,
        },
        network::{JoinFailure, WifiJoin, WifiNetwork},
        pairing::{envelope, qr_png, SetupDisplay, SetupFailure, SetupKind, SetupRequest},
    },
    repositories::display::FileAssets,
};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xd9];
const FINGERPRINT: &str = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";
const EXPIRES_AT: i64 = 1_700_000_000_000;
struct Fake {
    snapshot: Snapshot,
    preview: Option<Vec<u8>>,
    controls: Mutex<Vec<ScreenControl>>,
    refuse: bool,
}
impl DisplayPort for Fake {
    fn snapshot(&self) -> Snapshot {
        self.snapshot.clone()
    }
    fn preview(&self) -> Option<Vec<u8>> {
        self.preview.clone()
    }
    fn control(&self, control: ScreenControl) -> fambuddy_device::Result<()> {
        if self.refuse {
            return Err("refused".into());
        }
        self.controls.lock().unwrap().push(control);
        Ok(())
    }
    fn wifi_scan(&self) -> fambuddy_device::Result<Vec<WifiNetwork>> {
        if self.refuse {
            return Err("no radio".into());
        }
        Ok(vec![WifiNetwork {
            ssid: "Home".into(),
            signal: 80,
            secure: true,
            active: true,
        }])
    }
    fn wifi_join(&self, join: WifiJoin) -> Result<(), JoinFailure> {
        match join.pin.as_str() {
            "1234" => Ok(()),
            "0000" => Err(JoinFailure::Locked),
            _ => Err(JoinFailure::Pin),
        }
    }
    fn setup_code(&self, request: SetupRequest) -> Result<SetupDisplay, SetupFailure> {
        match request.pin() {
            "1234" => Ok(SetupDisplay {
                image: qr_png(
                    &envelope(
                        request.kind(),
                        format!("vfp_{}", "a1b2c3d4".repeat(8)),
                        Some("fambuddy"),
                        Some(5443),
                        FINGERPRINT,
                    )
                    .encode()
                    .unwrap(),
                )
                .unwrap(),
                expires_at: EXPIRES_AT,
            }),
            "0000" => Err(SetupFailure::Locked),
            _ => Err(SetupFailure::Pin),
        }
    }
}
fn speaking() -> Snapshot {
    Snapshot {
        messages: vec![Message {
            id: "message".into(),
            role: Role::Buddy,
            text: "Authorized words <script>not HTML</script>".into(),
        }],
        wake_word: "hey buddy".into(),
        volume: 40,
        mute: MuteSource::None,
        camera: CameraState::Watching,
        preview: true,
        ..Snapshot::empty(DisplayState::Speaking)
    }
}
fn fake(refuse: bool) -> Arc<Fake> {
    Arc::new(Fake {
        snapshot: speaking(),
        preview: Some(JPEG.to_vec()),
        controls: Mutex::new(vec![]),
        refuse,
    })
}
fn source() -> DisplaySource {
    fake(false)
}
fn options(path: &std::path::Path) -> DisplayOptions {
    DisplayOptions {
        enabled: true,
        uid: Some(unsafe { libc::geteuid() }),
        socket: path.into(),
    }
}
#[test]
fn private_socket_auth_framing_bounds_and_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("display.sock");
    let options = options(&path);
    {
        let _server = DisplayServer::bind(&options, source()).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o660
        );
        let value = read_snapshot(&path).unwrap();
        assert_eq!(value.messages[0].role, Role::Buddy);
        for body in [
            b"{\"action\":\"wake\"}\n".as_slice(),
            b"{\"action\":\"snapshot\",\"extra\":1}\n",
            b"bad\n",
            b"{\"action\":\"snapshot\"}",
        ] {
            let mut client = UnixStream::connect(&path).unwrap();
            assert_eq!(peer_uid(&client).unwrap(), unsafe { libc::geteuid() });
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            client.write_all(body).unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            let mut result = Vec::new();
            let _ = client.read_to_end(&mut result);
            assert!(result.is_empty());
        }
    }
    assert!(!path.exists());
    let denied = DisplayOptions {
        uid: Some(options.uid.unwrap() + 1),
        ..options.clone()
    };
    {
        let _server = DisplayServer::bind(&denied, source()).unwrap();
        assert!(read_snapshot(&path).is_err());
    }
    fs::write(&path, "private").unwrap();
    assert!(DisplayServer::bind(&options, source()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "private");
    fs::remove_file(&path).unwrap();
    let target = dir.path().join("target");
    fs::write(&target, "secret").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(DisplayServer::bind(&options, source()).is_err());
    fs::remove_file(&path).unwrap();
    let disabled = DisplayOptions {
        enabled: false,
        ..options.clone()
    };
    assert!(DisplayServer::bind(&disabled, source()).is_err());
    let no_uid = DisplayOptions {
        uid: None,
        ..options.clone()
    };
    assert!(DisplayServer::bind(&no_uid, source()).is_err());
    {
        let _stale = UnixListener::bind(&path).unwrap();
    }
    let server = DisplayServer::bind(&options, source()).unwrap();
    fs::remove_file(&path).unwrap();
    fs::write(&path, "replacement").unwrap();
    drop(server);
    assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
}
#[test]
fn socket_serves_frames_and_only_the_screen_controls() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("display.sock");
    let display = fake(false);
    {
        let _server = DisplayServer::bind(&options(&path), display.clone()).unwrap();
        let snapshot = read_snapshot(&path).unwrap();
        assert_eq!(snapshot.wake_word, "hey buddy");
        assert_eq!(snapshot.camera, CameraState::Watching);
        assert_eq!(read_preview(&path).unwrap(), Some(JPEG.to_vec()));
        send_control(&path, ScreenControl::Mute).unwrap();
        send_control(&path, ScreenControl::Unmute).unwrap();
        send_control(&path, ScreenControl::Volume(70)).unwrap();
        send_control(
            &path,
            ScreenControl::Theme(fambuddy_device::domain::display::Theme::Dark),
        )
        .unwrap();
        assert_eq!(
            *display.controls.lock().unwrap(),
            vec![
                ScreenControl::Mute,
                ScreenControl::Unmute,
                ScreenControl::Volume(70),
                ScreenControl::Theme(fambuddy_device::domain::display::Theme::Dark)
            ]
        );
        for body in [
            b"{\"action\":\"volume\",\"level\":101}\n".as_slice(),
            b"{\"action\":\"volume\"}\n",
            b"{\"action\":\"mute\",\"extra\":1}\n",
            b"{\"action\":\"wifi\"}\n",
            b"{\"action\":\"theme\",\"theme\":\"blue\"}\n",
        ] {
            let mut client = UnixStream::connect(&path).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            client.write_all(body).unwrap();
            let mut result = Vec::new();
            let _ = client.read_to_end(&mut result);
            assert!(result.is_empty());
        }
        assert_eq!(display.controls.lock().unwrap().len(), 4);
        assert_eq!(wifi_scan(&path).unwrap()[0].ssid, "Home");
        let join = |pin: &str| WifiJoin::new("Home", Some("correct horse"), pin).unwrap();
        assert_eq!(wifi_join(&path, join("1234")).unwrap(), Ok(()));
        assert_eq!(
            wifi_join(&path, join("9999")).unwrap(),
            Err(JoinFailure::Pin)
        );
        assert_eq!(
            wifi_join(&path, join("0000")).unwrap(),
            Err(JoinFailure::Locked)
        );
        let ask = |pin: &str| SetupRequest::new(pin, SetupKind::Lan).unwrap();
        let shown = setup_code(&path, ask("1234")).unwrap().unwrap();
        assert!(shown.image.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_eq!(shown.expires_at, EXPIRES_AT);
        assert!(matches!(
            setup_code(&path, ask("0000")).unwrap(),
            Err(SetupFailure::Locked)
        ));
        assert!(matches!(
            setup_code(&path, ask("9999")).unwrap(),
            Err(SetupFailure::Pin)
        ));
        for body in [
            b"{\"action\":\"setup_code\",\"kind\":\"lan\"}\n".as_slice(),
            b"{\"action\":\"setup_code\",\"kind\":\"carrier-pigeon\",\"pin\":\"1234\"}\n",
            b"{\"action\":\"setup_code\",\"kind\":\"lan\",\"pin\":\"12\"}\n",
            b"{\"action\":\"setup_code\",\"kind\":\"lan\",\"pin\":1234}\n",
            b"{\"action\":\"setup_code\",\"kind\":\"lan\",\"pin\":\"1234\",\"extra\":1}\n",
        ] {
            let mut client = UnixStream::connect(&path).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            client.write_all(body).unwrap();
            let mut result = Vec::new();
            let _ = client.read_to_end(&mut result);
            assert!(result.is_empty(), "{}", String::from_utf8_lossy(body));
        }
        for body in [
            b"{\"action\":\"wifi_join\",\"ssid\":\"Home\",\"password\":\"short\",\"pin\":\"1234\"}\n".as_slice(),
            b"{\"action\":\"wifi_join\",\"ssid\":\"Home\",\"password\":7,\"pin\":\"1234\"}\n",
            b"{\"action\":\"wifi_join\",\"ssid\":\"Home\",\"pin\":\"1234\"}\n",
            b"{\"action\":\"wifi_scan\",\"extra\":1}\n",
        ] {
            let mut client = UnixStream::connect(&path).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            client.write_all(body).unwrap();
            let mut result = Vec::new();
            let _ = client.read_to_end(&mut result);
            assert!(result.is_empty());
        }
    }
    let refusing = fake(true);
    let no_frame = Arc::new(Fake {
        snapshot: speaking(),
        preview: None,
        controls: Mutex::new(vec![]),
        refuse: false,
    });
    {
        let _server = DisplayServer::bind(&options(&path), refusing).unwrap();
        assert!(send_control(&path, ScreenControl::Mute).is_err());
        assert!(wifi_scan(&path).unwrap().is_empty());
    }
    {
        let _server = DisplayServer::bind(&options(&path), no_frame).unwrap();
        assert_eq!(read_preview(&path).unwrap(), None);
    }
    for reply in [
        b"{\"jpeg\":\"bm90IGEganBlZw==\"}\n".to_vec(),
        b"{\"jpeg\":\"!!\"}\n".to_vec(),
        b"{\"jpeg\":null,\"x\":1}\n".to_vec(),
    ] {
        let fake_path = dir.path().join("fake-preview.sock");
        let _ = fs::remove_file(&fake_path);
        let server = UnixListener::bind(&fake_path).unwrap();
        let worker = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let mut request = [0u8; 64];
            let _ = client.read(&mut request);
            let _ = client.write_all(&reply);
        });
        assert!(read_preview(&fake_path).is_err());
        worker.join().unwrap();
    }
}

#[test]
fn ipc_proxy_rejects_partial_oversized_and_slow_drip_responses() {
    let dir = tempfile::tempdir().unwrap();
    for (index, body) in [
        b"".to_vec(),
        b"{}\nmore".to_vec(),
        b"invalid\n".to_vec(),
        vec![b'x'; 131073],
    ]
    .into_iter()
    .enumerate()
    {
        let path = dir.path().join(format!("socket-{index}"));
        let server = UnixListener::bind(&path).unwrap();
        let worker = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let mut request = [0u8; 22];
            let _ = client.read(&mut request);
            let _ = client.write_all(&body);
        });
        assert!(read_snapshot(&path).is_err());
        worker.join().unwrap();
    }
    let path = dir.path().join("slow");
    let server = UnixListener::bind(&path).unwrap();
    let worker = std::thread::spawn(move || {
        let (mut client, _) = server.accept().unwrap();
        for _ in 0..12 {
            if client.write_all(b" ").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    });
    let start = Instant::now();
    assert!(read_snapshot(&path).is_err());
    assert!(start.elapsed() < Duration::from_secs(1));
    worker.join().unwrap();
}

async fn request(
    address: std::net::SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
    method: &str,
) -> String {
    send(address, path, headers, method, "").await
}
async fn send(
    address: std::net::SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
    method: &str,
    body: &str,
) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let host = if headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        String::new()
    } else {
        format!("Host: {address}\r\n")
    };
    let mut text = format!("{method} {path} HTTP/1.1\r\n{host}Connection: close\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() {
        text.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    text.push_str("\r\n");
    text.push_str(body);
    stream.write_all(text.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    String::from_utf8_lossy(&response).into_owned()
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_http_requires_origin_and_token_and_never_serves_private_files() {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets");
    fs::create_dir(&assets).unwrap();
    fs::write(assets.join("index.html"), "<main>Buddy</main>").unwrap();
    fs::write(dir.path().join("secret"), "private credential").unwrap();
    let socket = dir.path().join("display.sock");
    let display = fake(false);
    let _ipc = DisplayServer::bind(&options(&socket), display.clone()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let token = "ab".repeat(32);
    let router = viewer::application(
        Arc::new(FileAssets::new(&assets).unwrap()),
        socket.clone(),
        token.clone(),
        address.to_string(),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let index = request(address, "/", &[], "GET").await;
    assert!(index.starts_with("HTTP/1.1 200"));
    assert!(index.contains("cache-control: no-store"));
    assert!(index.contains("content-security-policy:"));
    assert!(index.contains("frame-ancestors 'none'"));
    assert!(index.contains("<main>Buddy</main>"));
    let success = request(
        address,
        "/api/state",
        &[("X-Buddy-Display-Token", &token)],
        "GET",
    )
    .await;
    assert!(success.starts_with("HTTP/1.1 200"));
    assert!(success.contains("Authorized words"));
    for headers in [
        vec![],
        vec![("X-Buddy-Display-Token", "wrong")],
        vec![
            ("X-Buddy-Display-Token", &token),
            ("Origin", "https://evil.example"),
        ],
        vec![
            ("X-Buddy-Display-Token", &token),
            ("X-Buddy-Display-Token", &token),
        ],
        vec![("Host", "evil.example")],
    ] {
        assert!(request(address, "/api/state", &headers, "GET")
            .await
            .starts_with("HTTP/1.1 403"));
    }
    let origin = format!("http://{address}");
    assert!(request(
        address,
        "/api/state",
        &[("X-Buddy-Display-Token", &token), ("Origin", &origin)],
        "GET"
    )
    .await
    .starts_with("HTTP/1.1 200"));
    for path in [
        "/../secret",
        "/%2e%2e/secret",
        "/%zz",
        "/%ff",
        "/foo%00",
        "/foo%5cbar",
        "/?query=1",
    ] {
        assert!(
            request(address, path, &[], "GET")
                .await
                .starts_with("HTTP/1.1 400"),
            "path {path}"
        );
    }
    assert!(request(address, "/missing", &[], "GET")
        .await
        .starts_with("HTTP/1.1 404"));
    for method in ["POST", "PUT", "DELETE", "OPTIONS", "HEAD"] {
        assert!(request(address, "/api/state", &[], method)
            .await
            .starts_with("HTTP/1.1 405"));
    }
    let preview = request(
        address,
        "/api/preview",
        &[("X-Buddy-Display-Token", &token)],
        "GET",
    )
    .await;
    assert!(preview.starts_with("HTTP/1.1 200"));
    assert!(preview.contains("content-type: image/jpeg"));
    assert!(request(address, "/api/preview", &[], "GET")
        .await
        .starts_with("HTTP/1.1 403"));
    let json = ("Content-Type", "application/json");
    let mute = r#"{"action":"mute"}"#;
    assert!(send(
        address,
        "/api/control",
        &[("X-Buddy-Display-Token", &token), ("Origin", &origin), json],
        "POST",
        mute,
    )
    .await
    .starts_with("HTTP/1.1 204"));
    assert!(send(
        address,
        "/api/control",
        &[("X-Buddy-Display-Token", &token), ("Origin", &origin), json],
        "POST",
        r#"{"action":"volume","level":55}"#,
    )
    .await
    .starts_with("HTTP/1.1 204"));
    assert_eq!(
        *display.controls.lock().unwrap(),
        vec![ScreenControl::Mute, ScreenControl::Volume(55)]
    );
    for headers in [
        vec![("Origin", origin.as_str()), json],
        vec![("X-Buddy-Display-Token", token.as_str()), json],
        vec![
            ("X-Buddy-Display-Token", token.as_str()),
            ("Origin", "https://evil.example"),
            json,
        ],
        vec![
            ("X-Buddy-Display-Token", token.as_str()),
            ("Origin", origin.as_str()),
            ("Content-Type", "text/plain"),
        ],
    ] {
        assert!(send(address, "/api/control", &headers, "POST", mute)
            .await
            .starts_with("HTTP/1.1 403"));
    }
    let allowed = [
        ("X-Buddy-Display-Token", token.as_str()),
        ("Origin", origin.as_str()),
        json,
    ];
    for body in [
        r#"{"action":"snapshot"}"#,
        r#"{"action":"volume","level":300}"#,
        "nope",
    ] {
        assert!(send(address, "/api/control", &allowed, "POST", body)
            .await
            .starts_with("HTTP/1.1 400"));
    }
    assert!(
        send(address, "/api/control", &allowed, "POST", &"x".repeat(600))
            .await
            .starts_with("HTTP/1.1 413")
    );
    assert!(send(address, "/api/other", &allowed, "POST", mute)
        .await
        .starts_with("HTTP/1.1 405"));
    assert_eq!(display.controls.lock().unwrap().len(), 2);
    let scan = send(
        address,
        "/api/wifi",
        &allowed,
        "POST",
        r#"{"action":"wifi_scan"}"#,
    )
    .await;
    assert!(scan.starts_with("HTTP/1.1 200"));
    assert!(scan.contains(r#""ssid":"Home""#));
    let joined = send(
        address,
        "/api/wifi",
        &allowed,
        "POST",
        r#"{"action":"wifi_join","ssid":"Home","password":"correct horse","pin":"1234"}"#,
    )
    .await;
    assert!(joined.contains(r#"{"ok":true}"#));
    let wrong = send(
        address,
        "/api/wifi",
        &allowed,
        "POST",
        r#"{"action":"wifi_join","ssid":"Home","password":null,"pin":"9999"}"#,
    )
    .await;
    assert!(wrong.contains(r#""reason":"pin""#));
    let qr = send(
        address,
        "/api/pairing",
        &allowed,
        "POST",
        r#"{"action":"setup_code","kind":"lan","pin":"1234"}"#,
    )
    .await;
    assert!(qr.starts_with("HTTP/1.1 200"));
    assert!(qr.to_lowercase().contains("content-type: image/png"));
    assert!(qr
        .to_lowercase()
        .contains(&format!("x-buddy-setup-expires-at: {EXPIRES_AT}")));
    assert!(qr.contains("PNG"), "the body is the image itself");
    // The code is in the pixels. It must not also be in the reply.
    assert!(!qr.contains("vfp_"));
    let locked = send(
        address,
        "/api/pairing",
        &allowed,
        "POST",
        r#"{"action":"setup_code","kind":"lan","pin":"0000"}"#,
    )
    .await;
    assert!(locked.starts_with("HTTP/1.1 409"));
    assert!(locked.contains(r#""reason":"locked""#));
    // One surface per request: neither accepts the other's.
    for (path, body) in [
        ("/api/pairing", r#"{"action":"wifi_scan"}"#),
        (
            "/api/wifi",
            r#"{"action":"setup_code","kind":"lan","pin":"1234"}"#,
        ),
        (
            "/api/control",
            r#"{"action":"setup_code","kind":"lan","pin":"1234"}"#,
        ),
        (
            "/api/pairing",
            r#"{"action":"setup_code","kind":"lan","pin":"12"}"#,
        ),
    ] {
        assert!(
            send(address, path, &allowed, "POST", body)
                .await
                .starts_with("HTTP/1.1 400"),
            "{path} {body}"
        );
    }
    for (path, body) in [
        ("/api/wifi", mute),
        ("/api/control", r#"{"action":"wifi_scan"}"#),
    ] {
        assert!(send(address, path, &allowed, "POST", body)
            .await
            .starts_with("HTTP/1.1 400"));
    }
    assert!(send(
        address,
        "/api/wifi",
        &[("Origin", origin.as_str()), json],
        "POST",
        r#"{"action":"wifi_scan"}"#
    )
    .await
    .starts_with("HTTP/1.1 403"));
    fs::remove_file(&socket).unwrap();
    assert!(send(address, "/api/control", &allowed, "POST", mute)
        .await
        .starts_with("HTTP/1.1 409"));
    assert!(send(
        address,
        "/api/wifi",
        &allowed,
        "POST",
        r#"{"action":"wifi_scan"}"#
    )
    .await
    .starts_with("HTTP/1.1 409"));
    assert!(request(
        address,
        "/api/preview",
        &[("X-Buddy-Display-Token", &token)],
        "GET"
    )
    .await
    .starts_with("HTTP/1.1 204"));
    let offline = request(
        address,
        "/api/state",
        &[("X-Buddy-Display-Token", &token)],
        "GET",
    )
    .await;
    assert!(offline.contains("\"state\":\"offline\""));
    assert!(!offline.contains("Authorized words"));
    server.abort();
}

#[test]
fn ipc_connect_backlog_is_bounded_and_recovers_when_a_slot_opens() {
    use std::os::fd::AsRawFd;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("backlog.sock");
    let listener = UnixListener::bind(&path).unwrap();
    assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 0) }, 0);
    let queued = UnixStream::connect(&path).unwrap();
    let start = Instant::now();
    assert!(read_snapshot(&path)
        .unwrap_err()
        .to_string()
        .contains("deadline"));
    assert!(start.elapsed() >= Duration::from_millis(450));
    assert!(start.elapsed() < Duration::from_secs(1));
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        drop(listener.accept().unwrap());
        drop(queued);
        let (stream, _) = listener.accept().unwrap();
        fambuddy_device::adapters::linux::display_ipc::serve(
            stream,
            unsafe { libc::geteuid() },
            &source(),
        )
        .unwrap();
    });
    assert_eq!(read_snapshot(&path).unwrap().state, DisplayState::Speaking);
    worker.join().unwrap();
    for path in ["", "invalid\0path", &"x".repeat(108)] {
        assert!(read_snapshot(std::path::Path::new(path)).is_err());
    }
    assert!(read_snapshot(&dir.path().join("absent")).is_err());
}

#[test]
fn display_request_workers_and_payloads_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bounded.sock");
    let server = DisplayServer::bind(&options(&path), source()).unwrap();
    let mut held = Vec::new();
    for _ in 0..4 {
        held.push(UnixStream::connect(&path).unwrap());
    }
    std::thread::sleep(Duration::from_millis(80));
    assert!(
        read_snapshot(&path).is_err(),
        "fifth worker must not be admitted"
    );
    drop(held);
    std::thread::sleep(Duration::from_millis(30));
    assert!(read_snapshot(&path).is_ok());
    let mut client = UnixStream::connect(&path).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    client.write_all(&vec![b'x'; 1025]).unwrap();
    let mut response = Vec::new();
    let _ = client.read_to_end(&mut response);
    assert!(response.is_empty());
    drop(client);
    drop(server);
    let oversized: DisplaySource = Arc::new(Fake {
        snapshot: Snapshot {
            messages: vec![Message {
                id: "one".into(),
                role: Role::Buddy,
                text: "x".repeat(131073),
            }],
            ..Snapshot::empty(DisplayState::Speaking)
        },
        preview: None,
        controls: Mutex::new(vec![]),
        refuse: false,
    });
    let _server = DisplayServer::bind(&options(&path), oversized).unwrap();
    assert!(read_snapshot(&path).is_err());
}

// Dedicated child-test entry point isolates desktop and PATH environment changes
// from all other tests. This runs the real viewer lifecycle, never a mock UI.
#[test]
fn viewer_process_driver() {
    if std::env::var_os("FAMBUDDY_VIEWER_DRIVER").is_none() {
        return;
    }
    let options = viewer::ViewerOptions {
        socket: std::env::var_os("FAMBUDDY_VIEWER_SOCKET").unwrap().into(),
        assets: std::env::var_os("FAMBUDDY_VIEWER_ASSETS").unwrap().into(),
        port: std::env::var("FAMBUDDY_VIEWER_PORT")
            .unwrap()
            .parse()
            .unwrap(),
        no_browser: std::env::var_os("FAMBUDDY_NO_BROWSER").is_some(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runtime.block_on(viewer::run(options));
    assert_eq!(
        result.is_err(),
        std::env::var_os("FAMBUDDY_EXPECT_ERROR").is_some(),
        "viewer result: {result:?}"
    );
}

fn viewer_child(
    root: &std::path::Path,
    assets: &std::path::Path,
    browser: bool,
) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "viewer_process_driver", "--nocapture"])
        .env_clear()
        .env("FAMBUDDY_VIEWER_DRIVER", "1")
        .env("FAMBUDDY_VIEWER_SOCKET", root.join("display.sock"))
        .env("FAMBUDDY_VIEWER_ASSETS", assets)
        .env("FAMBUDDY_VIEWER_PORT", "0")
        .env("PATH", root.join("bin"))
        .env("TMPDIR", root)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if browser {
        command.env("DISPLAY", ":fixture");
    } else {
        command.env("FAMBUDDY_NO_BROWSER", "1");
    }
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    command
}
fn assert_child(mut child: std::process::Child) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            let output = child.wait_with_output().unwrap();
            panic!(
                "viewer did not stop: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
fn no_profiles(root: &std::path::Path) {
    assert!(
        !fs::read_dir(root).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("fambuddy-display-")),
        "temporary browser profile leaked"
    );
}

#[test]
fn native_viewer_desktop_fallback_browser_exit_and_private_profile_cleanup() {
    let root = tempfile::tempdir().unwrap();
    let assets = root.path().join("assets");
    let bin = root.path().join("bin");
    fs::create_dir(&assets).unwrap();
    fs::create_dir(&bin).unwrap();
    fs::write(assets.join("index.html"), "<main>Buddy</main>").unwrap();
    // No desktop must return before touching missing assets.
    let mut command = viewer_child(root.path(), &root.path().join("missing"), true);
    command.env_remove("DISPLAY");
    assert_child(command.spawn().unwrap());
    // No installed browser is optional and must clean the reserved profile.
    assert_child(viewer_child(root.path(), &assets, true).spawn().unwrap());
    no_profiles(root.path());
    // A non-executable browser is an actual spawn failure, also cleaned up.
    fs::write(bin.join("chromium"), "not executable").unwrap();
    fs::set_permissions(bin.join("chromium"), fs::Permissions::from_mode(0o600)).unwrap();
    assert_child(viewer_child(root.path(), &assets, true).spawn().unwrap());
    no_profiles(root.path());
    // The linked Rust test harness exits on Chromium's --kiosk argument. This
    // exercises native process launch/try_wait/drop, without fabricating a GUI.
    fs::remove_file(bin.join("chromium")).unwrap();
    std::os::unix::fs::symlink(std::env::current_exe().unwrap(), bin.join("chromium")).unwrap();
    assert_child(viewer_child(root.path(), &assets, true).spawn().unwrap());
    no_profiles(root.path());
}

#[test]
fn viewer_startup_failures_and_headless_http_shutdown_are_observable() {
    let root = tempfile::tempdir().unwrap();
    let assets = root.path().join("assets");
    fs::create_dir(&assets).unwrap();
    // Missing root and missing index are distinct startup errors.
    for path in [&root.path().join("missing"), &assets] {
        let mut command = viewer_child(root.path(), path, false);
        command.env("FAMBUDDY_EXPECT_ERROR", "1");
        assert_child(command.spawn().unwrap());
    }
    fs::write(assets.join("index.html"), "<main>Buddy</main>").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut command = viewer_child(root.path(), &assets, false);
    command
        .env("FAMBUDDY_EXPECT_ERROR", "1")
        .env("FAMBUDDY_VIEWER_PORT", port.to_string());
    assert_child(command.spawn().unwrap());
    drop(listener);
    let mut command = viewer_child(root.path(), &assets, false);
    command.env("FAMBUDDY_VIEWER_PORT", port.to_string());
    let child = command.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    // One whole request per attempt: a connection accepted or reset while the viewer is
    // still starting is retried like a refused one, until the deadline.
    let get = || -> std::io::Result<String> {
        let mut stream = std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))?;
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        write!(
            stream,
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        )?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        Ok(response)
    };
    loop {
        if let Ok(response) = get() {
            if !response.is_empty() {
                assert!(response.starts_with("HTTP/1.1 200"), "{response}");
                break;
            }
        }
        assert!(Instant::now() < deadline, "headless viewer failed to serve");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Graceful Ctrl-C must release the listener and finish the server task.
    assert_eq!(
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) },
        0
    );
    assert_child(child);
    assert!(std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok());
    no_profiles(root.path());
}

#[test]
fn viewer_sigterm_reaps_browser_and_removes_private_profile() {
    let root = tempfile::tempdir().unwrap();
    let assets = root.path().join("assets");
    let bin = root.path().join("bin");
    fs::create_dir(&assets).unwrap();
    fs::create_dir(&bin).unwrap();
    fs::write(assets.join("index.html"), "<main>Buddy</main>").unwrap();
    let pid_file = root.path().join("browser.pid");
    // Write in a child so concurrent viewer forks inherit no executable writer.
    assert!(std::process::Command::new("sh")
        .args(["-c", "printf '%s' \"$2\" > \"$1\"", "fixture"])
        .arg(bin.join("chromium"))
        .arg(format!(
            "#!/bin/sh\nprintf '%s' \"$$\" > '{}'\nexec /bin/sleep 60\n",
            pid_file.display()
        ))
        .status()
        .unwrap()
        .success());
    fs::set_permissions(bin.join("chromium"), fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = viewer_child(root.path(), &assets, true).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let browser_pid = loop {
        if let Ok(text) = fs::read_to_string(&pid_file) {
            if let Ok(pid) = text.parse::<libc::pid_t>() {
                break pid;
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("Viewer never launched fixture browser");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    assert_child(child);
    assert_eq!(
        unsafe { libc::kill(browser_pid, 0) },
        -1,
        "Browser survived viewer SIGTERM"
    );
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
    no_profiles(root.path());
}
