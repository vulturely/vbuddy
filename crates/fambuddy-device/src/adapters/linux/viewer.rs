//! Optional Linux graphical host: authenticated loopback HTTP and private Chromium.
use super::display_ipc::{
    read_preview, read_snapshot, send_control, setup_code, wifi_join, wifi_scan,
    Request as DisplayRequest,
};
use crate::{
    application::ports::display::AssetRepository,
    application::services::display::ViewerContent,
    domain::{
        display::{DisplayState, Snapshot},
        pairing::SetupDisplay,
    },
    repositories::display::{BrowserProfile, FileAssets},
    Result,
};
use axum::{
    body::Body,
    extract::State,
    http::{Request, Response, StatusCode},
    Router,
};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

pub use crate::domain::commands::ViewerOptions;
#[derive(Clone)]
struct Content {
    service: Arc<ViewerContent>,
    socket: PathBuf,
    token: String,
    host: String,
}
const CSP:&str="default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' blob:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

fn response(status: StatusCode, bytes: Vec<u8>, mime: &str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Security-Policy", CSP)
        .header("Referrer-Policy", "no-referrer")
        .header("Cross-Origin-Resource-Policy", "same-origin")
        .body(Body::from(bytes))
        .expect("Static response headers are valid")
}
fn denied(status: StatusCode) -> Response<Body> {
    response(status, vec![], "text/plain")
}
/// Which of the screen's POST surfaces a request arrived on, so one surface's request
/// cannot be sent to another. A boolean cannot say three, and a second boolean would be
/// the argument sprawl the coding rules forbid.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScreenRoute {
    Control,
    Wifi,
    Pairing,
}
/// The QR as the image itself, with its expiry in a header.
///
/// The bytes travel as an image because the screen's own policy allows `blob:` but not
/// `data:`, so the page makes an object URL of this reply and shows it. That also keeps
/// base64 and image encoding out of the screen's code, which is where the least code
/// belongs.
fn qr(shown: SetupDisplay) -> Response<Body> {
    let expires = shown.expires_at.to_string();
    let mut reply = response(StatusCode::OK, shown.image, "image/png");
    if let Ok(value) = axum::http::HeaderValue::from_str(&expires) {
        reply
            .headers_mut()
            .insert("X-Buddy-Setup-Expires-At", value);
    }
    reply
}
fn constant_token(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0u8, |difference, (l, r)| difference | (l ^ r))
            == 0
}
fn authorized(headers: &axum::http::HeaderMap, token: &str) -> bool {
    let tokens: Vec<_> = headers.get_all("X-Buddy-Display-Token").iter().collect();
    tokens.len() == 1 && tokens[0].to_str().is_ok_and(|v| constant_token(v, token))
}
/// The screen's controls and Wi-Fi. Besides the token, a request must come from this
/// page's own origin as JSON, so no other page can send one.
async fn screen_request(
    content: Content,
    request: Request<Body>,
    route: ScreenRoute,
) -> Response<Body> {
    let headers = request.headers();
    let expected_origin = format!("http://{}", content.host);
    let origin: Vec<_> = headers.get_all("Origin").iter().collect();
    let json = headers
        .get("Content-Type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == "application/json");
    if !authorized(headers, &content.token)
        || origin.len() != 1
        || origin[0].to_str().ok() != Some(expected_origin.as_str())
        || !json
    {
        return denied(StatusCode::FORBIDDEN);
    }
    let Ok(body) = axum::body::to_bytes(request.into_body(), 512).await else {
        return denied(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let socket = content.socket.clone();
    let reply = match (route, DisplayRequest::parse(&body)) {
        (ScreenRoute::Control, Ok(DisplayRequest::Control(control))) => {
            return match tokio::task::spawn_blocking(move || send_control(&socket, control)).await {
                Ok(Ok(())) => denied(StatusCode::NO_CONTENT),
                _ => denied(StatusCode::CONFLICT),
            };
        }
        (ScreenRoute::Wifi, Ok(DisplayRequest::WifiScan)) => {
            tokio::task::spawn_blocking(move || {
                wifi_scan(&socket).map(|networks| serde_json::json!({ "networks": networks }))
            })
            .await
        }
        (ScreenRoute::Wifi, Ok(DisplayRequest::WifiJoin(join))) => {
            tokio::task::spawn_blocking(move || {
                wifi_join(&socket, join).map(|joined| match joined {
                    Ok(()) => serde_json::json!({ "ok": true }),
                    Err(reason) => serde_json::json!({ "ok": false, "reason": reason }),
                })
            })
            .await
        }
        (ScreenRoute::Pairing, Ok(DisplayRequest::SetupCode(setup))) => {
            return match tokio::task::spawn_blocking(move || setup_code(&socket, setup)).await {
                Ok(Ok(Ok(shown))) => qr(shown),
                // The reason is what the screen tells the parent to do about it; the
                // status only says the code was not given.
                Ok(Ok(Err(reason))) => response(
                    StatusCode::CONFLICT,
                    serde_json::json!({ "reason": reason })
                        .to_string()
                        .into_bytes(),
                    "application/json",
                ),
                _ => denied(StatusCode::CONFLICT),
            };
        }
        _ => return denied(StatusCode::BAD_REQUEST),
    };
    match reply {
        Ok(Ok(value)) => response(
            StatusCode::OK,
            value.to_string().into_bytes(),
            "application/json",
        ),
        _ => denied(StatusCode::CONFLICT),
    }
}
async fn get(State(content): State<Content>, request: Request<Body>) -> Response<Body> {
    let post = request.method() == axum::http::Method::POST;
    if request.method() != axum::http::Method::GET && !post {
        return denied(StatusCode::METHOD_NOT_ALLOWED);
    }
    let headers = request.headers();
    let host: Vec<_> = headers.get_all("Host").iter().collect();
    let origin: Vec<_> = headers.get_all("Origin").iter().collect();
    let expected_origin = format!("http://{}", content.host);
    if host.len() != 1
        || host[0].to_str().ok() != Some(content.host.as_str())
        || !(origin.is_empty()
            || (origin.len() == 1 && origin[0].to_str().ok() == Some(expected_origin.as_str())))
    {
        return denied(StatusCode::FORBIDDEN);
    }
    if request.uri().query().is_some() {
        return denied(StatusCode::BAD_REQUEST);
    }
    let raw = request.uri().path().as_bytes();
    if raw.iter().enumerate().any(|(i, b)| {
        *b == b'%'
            && (i + 2 >= raw.len()
                || !raw[i + 1].is_ascii_hexdigit()
                || !raw[i + 2].is_ascii_hexdigit())
    }) {
        return denied(StatusCode::BAD_REQUEST);
    }
    let path = match percent_encoding::percent_decode_str(request.uri().path()).decode_utf8() {
        Ok(p) => p.into_owned(),
        Err(_) => return denied(StatusCode::BAD_REQUEST),
    };
    if !path.starts_with('/') || path.contains(['\\', '\0']) || path.split('/').any(|p| p == "..") {
        return denied(StatusCode::BAD_REQUEST);
    }
    if post {
        return match path.as_str() {
            "/api/control" => screen_request(content, request, ScreenRoute::Control).await,
            "/api/wifi" => screen_request(content, request, ScreenRoute::Wifi).await,
            "/api/pairing" => screen_request(content, request, ScreenRoute::Pairing).await,
            _ => denied(StatusCode::METHOD_NOT_ALLOWED),
        };
    }
    if path == "/api/preview" {
        if !authorized(headers, &content.token) {
            return denied(StatusCode::FORBIDDEN);
        }
        let socket = content.socket.clone();
        return match tokio::task::spawn_blocking(move || read_preview(&socket)).await {
            Ok(Ok(Some(jpeg))) => response(StatusCode::OK, jpeg, "image/jpeg"),
            _ => denied(StatusCode::NO_CONTENT),
        };
    }
    if path == "/api/state" {
        if !authorized(headers, &content.token) {
            return denied(StatusCode::FORBIDDEN);
        }
        let socket = content.socket.clone();
        let snapshot = tokio::task::spawn_blocking(move || {
            read_snapshot(&socket).unwrap_or_else(|_| Snapshot::empty(DisplayState::Offline))
        })
        .await
        .unwrap_or_else(|_| Snapshot::empty(DisplayState::Offline));
        return match serde_json::to_vec(&snapshot) {
            Ok(bytes) => response(StatusCode::OK, bytes, "application/json"),
            Err(_) => denied(StatusCode::INTERNAL_SERVER_ERROR),
        };
    }
    match content.service.asset(if path == "/" {
        "index.html"
    } else {
        &path[1..]
    }) {
        Ok(Some(asset)) => response(StatusCode::OK, asset.body, asset.content_type),
        Ok(None) => denied(StatusCode::NOT_FOUND),
        Err(_) => denied(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

struct Browser {
    child: Child,
    _profile: BrowserProfile,
}
impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn launch(url: &str) -> Result<Browser> {
    let profile = BrowserProfile::create()?;
    for executable in [
        "chromium",
        "chromium-browser",
        "google-chrome-stable",
        "google-chrome",
    ] {
        match Command::new(executable)
            .args([
                "--kiosk",
                "--incognito",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-sync",
                "--disable-translate",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-crash-reporter",
                "--disable-breakpad",
                "--disk-cache-size=0",
            ])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                return Ok(Browser {
                    child,
                    _profile: profile,
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err("Chromium is unavailable".into())
}

pub async fn run(options: ViewerOptions) -> Result<()> {
    if !options.no_browser
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
    {
        return Ok(());
    }
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let assets = Arc::new(FileAssets::new(&options.assets)?);
    if ViewerContent::new(assets.clone())
        .asset("index.html")?
        .is_none()
    {
        return Err("Build the display assets first".into());
    }
    let listener =
        tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, options.port)).await?;
    let host = listener.local_addr()?.to_string();
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let url = format!("http://{host}/#token={token}");
    let mut browser = if options.no_browser {
        None
    } else {
        match launch(&url) {
            Ok(browser) => Some(browser),
            Err(_) => return Ok(()),
        }
    };
    let router = application(assets, options.socket, token, host);
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await
    });
    loop {
        tokio::select! {result=tokio::signal::ctrl_c()=>{result?;break;},_=terminate.recv()=>break,_=tokio::time::sleep(Duration::from_millis(200))=>{
            if let Some(browser)=browser.as_mut(){if browser.child.try_wait()?.is_some(){break;}}
            if server.is_finished(){break;}
        }}
    }
    drop(browser);
    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

pub fn application(
    assets: Arc<dyn AssetRepository>,
    socket: PathBuf,
    token: String,
    host: String,
) -> Router {
    Router::new().fallback(get).with_state(Content {
        service: Arc::new(ViewerContent::new(assets)),
        socket,
        token,
        host,
    })
}
