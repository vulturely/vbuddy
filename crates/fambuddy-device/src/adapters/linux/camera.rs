//! Native V4L2 process lifetime and MJPEG-to-VP8 adapters.
pub use crate::application::services::capture::camera::validate_jpeg;
use std::{
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};
use webrtc::{
    media::Sample, track::track_local::track_local_static_sample::TrackLocalStaticSample,
};
type VideoAuthority = Arc<dyn Fn(&str, bool) -> bool + Send + Sync>;
pub async fn encode_video(
    mut frames: mpsc::Receiver<(Instant, Vec<u8>)>,
    track: Arc<TrackLocalStaticSample>,
    session: String,
    authorized: VideoAuthority,
) {
    let mut command = tokio::process::Command::new("ffmpeg");
    command
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-framerate",
            "10",
            "-i",
            "pipe:0",
            "-an",
            "-threads",
            "1",
            "-c:v",
            "libvpx",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-pix_fmt",
            "yuv420p",
            "-f",
            "ivf",
            "-flush_packets",
            "1",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let Ok(mut child) = command.spawn() else {
        return;
    };
    let Some(mut input) = child.stdin.take() else {
        return;
    };
    let Some(mut output) = child.stdout.take() else {
        return;
    };
    let writer_auth = Arc::clone(&authorized);
    let writer_session = session.clone();
    let writer = tokio::spawn(async move {
        while let Some((time, jpeg)) = frames.recv().await {
            if !writer_auth(&writer_session, true) {
                break;
            }
            if time.elapsed() > Duration::from_millis(250) || validate_jpeg(&jpeg).is_err() {
                continue;
            }
            if tokio::time::timeout(Duration::from_millis(200), input.write_all(&jpeg))
                .await
                .map_or(true, |r| r.is_err())
            {
                break;
            }
        }
    });
    let work = async {
        let mut header = [0; 32];
        output.read_exact(&mut header).await?;
        if &header[..4] != b"DKIF" || &header[8..12] != b"VP80" {
            return Err::<(), crate::Error>("Invalid native VP8 stream".into());
        }
        loop {
            if !authorized(&session, true) {
                break;
            }
            let mut header = [0; 12];
            output.read_exact(&mut header).await?;
            let size = u32::from_le_bytes(header[..4].try_into()?) as usize;
            if size == 0 || size > 524288 {
                return Err("Invalid encoded video frame".into());
            }
            let mut frame = vec![0; size];
            output.read_exact(&mut frame).await?;
            if !authorized(&session, true) {
                break;
            }
            track
                .write_sample(&Sample {
                    data: frame.into(),
                    duration: Duration::from_millis(100),
                    ..Default::default()
                })
                .await?;
        }
        Ok(())
    };
    tokio::pin!(work);
    loop {
        tokio::select! {_=&mut work=>break,_=tokio::time::sleep(Duration::from_millis(25))=>{if !authorized(&session,true){break;}}}
    }
    writer.abort();
    let _ = child.kill().await;
    let _ = child.wait().await;
}

use crate::application::ports::camera::{CameraHost, FrameSource, Shot};
use std::{
    io::Read,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
struct NativeFrames {
    child: Child,
    output: ChildStdout,
    authorized: Arc<Mutex<Instant>>,
    stopped: Arc<AtomicBool>,
    watchdog: Option<std::thread::JoinHandle<()>>,
}
impl NativeFrames {
    fn open(device: &str, program: &Path, shot: Shot) -> crate::Result<Self> {
        // A page to read needs more detail than the live view.
        let (size, quality) = match shot {
            Shot::Live => ("640x360", "5"),
            Shot::Still => ("1280x720", "4"),
        };
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(program);
        let parent = unsafe { libc::getpid() };
        // Kernel-enforced cleanup also covers abrupt capture-host termination.
        // The parent check closes the race between fork and installing PDEATHSIG.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(std::io::Error::other("Camera parent exited"));
                }
                Ok(())
            });
        }
        let mut child = command
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "v4l2",
                "-framerate",
                "10",
                "-video_size",
                size,
                "-i",
                device,
                "-an",
                "-threads",
                "1",
                "-c:v",
                "mjpeg",
                "-q:v",
                quality,
                "-f",
                "image2pipe",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let output = child.stdout.take().ok_or("Missing camera output")?;
        let authorized = Arc::new(Mutex::new(Instant::now()));
        let stopped = Arc::new(AtomicBool::new(false));
        let time = Arc::clone(&authorized);
        let stop = Arc::clone(&stopped);
        let pid = child.id() as i32;
        let watchdog = std::thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                if time.lock().expect("Camera clock poisoned").elapsed()
                    >= Duration::from_millis(250)
                {
                    unsafe {
                        libc::kill(pid, libc::SIGKILL);
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        Ok(Self {
            child,
            output,
            authorized,
            stopped,
            watchdog: Some(watchdog),
        })
    }
}
impl FrameSource for NativeFrames {
    fn read(&mut self) -> crate::Result<Option<Vec<u8>>> {
        let mut descriptor = libc::pollfd {
            fd: self.output.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut descriptor, 1, 25) };
        if ready < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if ready == 0 {
            return Ok(None);
        }
        let mut bytes = vec![0; 16384];
        let size = self.output.read(&mut bytes)?;
        if size == 0 {
            return Err("Camera disconnected".into());
        }
        bytes.truncate(size);
        Ok(Some(bytes))
    }
    fn authorize(&mut self) {
        *self.authorized.lock().expect("Camera clock poisoned") = Instant::now();
    }
}
impl Drop for NativeFrames {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(thread) = self.watchdog.take() {
            let _ = thread.join();
        }
        let _ = super::audio::reap(&mut self.child);
    }
}
struct NativeHost<'a> {
    config: &'a crate::domain::configuration::Configuration,
    program: PathBuf,
    stopped: Arc<AtomicBool>,
    /// Reads the text on a photo of a page, offline.
    reader: super::ocr::Tesseract,
}
impl CameraHost for NativeHost<'_> {
    type Source = NativeFrames;
    fn settings(&mut self) -> crate::Result<serde_json::Value> {
        super::ipc::request(
            &self.config.socket,
            &serde_json::json!({"action":"settings"}),
        )
    }
    fn open(&mut self, device: &str, shot: Shot) -> crate::Result<NativeFrames> {
        NativeFrames::open(device, &self.program, shot)
    }
    fn publish(&mut self, session: &str, frame: Vec<u8>) -> crate::Result<()> {
        use base64::Engine;
        super::ipc::request(
            &self.config.socket,
            &serde_json::json!({"action":"video","session":session,"jpeg":base64::engine::general_purpose::STANDARD.encode(frame)}),
        )?;
        Ok(())
    }
    fn read_text(&mut self, photo: &[u8]) -> crate::Result<String> {
        self.reader.read(photo)
    }
    fn deliver(&mut self, request: &str, text: &str) -> crate::Result<()> {
        super::ipc::request(
            &self.config.socket,
            &serde_json::json!({"action":"reading","request":request,"text":text}),
        )?;
        Ok(())
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn wait(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
    fn running(&mut self) -> bool {
        !self.stopped.load(Ordering::Acquire)
    }
}
pub fn capture(config: crate::domain::configuration::Configuration) -> crate::Result<()> {
    capture_until(config, Arc::new(AtomicBool::new(false)))
}
pub fn capture_until(
    config: crate::domain::configuration::Configuration,
    stopped: Arc<AtomicBool>,
) -> crate::Result<()> {
    crate::application::services::capture::camera::run(
        &mut NativeHost {
            config: &config,
            program: "ffmpeg".into(),
            stopped,
            reader: super::ocr::Tesseract::default(),
        },
        config.camera.as_deref(),
    )
}
#[cfg(test)]
#[path = "../../tests/linux/camera.rs"]
mod tests;
