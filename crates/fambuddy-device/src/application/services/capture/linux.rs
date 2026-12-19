use crate::{
    adapters::linux::{capture::Microphone, ipc::request, recognition::VoskRecognizer},
    application::ports::runtime::{CaptureHost, MicrophoneInput, RecognizerInput},
    domain::configuration::Configuration,
};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_signal: libc::c_int) {
    STOP.store(true, Ordering::Release);
}
struct Signals {
    interrupt: libc::sighandler_t,
    terminate: libc::sighandler_t,
}
impl Signals {
    fn install() -> crate::Result<Self> {
        STOP.store(false, Ordering::Release);
        let interrupt =
            unsafe { libc::signal(libc::SIGINT, stop as *const () as libc::sighandler_t) };
        if interrupt == libc::SIG_ERR {
            return Err(std::io::Error::last_os_error().into());
        }
        let terminate =
            unsafe { libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t) };
        if terminate == libc::SIG_ERR {
            unsafe {
                libc::signal(libc::SIGINT, interrupt);
            }
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self {
            interrupt,
            terminate,
        })
    }
}
impl Drop for Signals {
    fn drop(&mut self) {
        unsafe {
            libc::signal(libc::SIGINT, self.interrupt);
            libc::signal(libc::SIGTERM, self.terminate);
        }
    }
}
struct LinuxCaptureHost<'a> {
    config: &'a Configuration,
    stop: Arc<AtomicBool>,
}
impl CaptureHost for LinuxCaptureHost<'_> {
    type Microphone = Microphone;
    fn request(&mut self, value: &Value) -> crate::Result<Value> {
        request(&self.config.socket, value)
    }
    fn open_microphone(&mut self) -> crate::Result<Option<Microphone>> {
        Microphone::open(self.config)
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn wait(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
    fn running(&mut self) -> bool {
        !self.stop.load(Ordering::Acquire) && !STOP.load(Ordering::Acquire)
    }
}
impl RecognizerInput for VoskRecognizer {
    fn accept(&mut self, pcm: &[u8]) -> crate::Result<Option<Vec<u8>>> {
        self.accept(pcm)
    }
    fn reset(&mut self) {
        self.reset();
    }
}
impl MicrophoneInput for Microphone {
    fn read(&mut self) -> crate::Result<Option<Vec<u8>>> {
        self.read()
    }
}
pub fn run(config: &Configuration) -> crate::Result<()> {
    let _signals = Signals::install()?;
    run_until(config, Arc::new(AtomicBool::new(false)))
}
pub fn run_until(config: &Configuration, stop: Arc<AtomicBool>) -> crate::Result<()> {
    if let Some(device) = &config.camera {
        super::camera::validate_device(device)?;
    }
    let mut recognizer =
        VoskRecognizer::open_library(&config.vosk_library, &config.model, &config.speaker_model)?;
    let camera_config = config.clone();
    let camera_stop = std::sync::Arc::clone(&stop);
    let camera = std::thread::spawn(move || {
        let _ = crate::adapters::linux::camera::capture_until(camera_config, camera_stop);
    });
    let result = super::runtime::run(
        config,
        &mut recognizer,
        &mut LinuxCaptureHost {
            config,
            stop: Arc::clone(&stop),
        },
    );
    stop.store(true, std::sync::atomic::Ordering::Release);
    camera.join().map_err(|_| "Camera worker failed")?;
    result
}
pub fn enroll(config: &Configuration) -> crate::Result<Vec<Vec<f64>>> {
    let _signals = Signals::install()?;
    crate::application::services::enrollment::enroll(
        &mut LinuxCaptureHost {
            config,
            stop: Arc::new(AtomicBool::new(false)),
        },
        Box::new(|| {
            VoskRecognizer::open_library(&config.vosk_library, &config.model, &config.speaker_model)
        }),
    )
}
pub fn listen_test(config: &Configuration, seconds: u64) -> crate::Result<serde_json::Value> {
    let _signals = Signals::install()?;
    crate::application::services::listen_test::listen(
        &mut LinuxCaptureHost {
            config,
            stop: Arc::new(AtomicBool::new(false)),
        },
        Box::new(|| {
            VoskRecognizer::open_library(&config.vosk_library, &config.model, &config.speaker_model)
        }),
        config.speaker_similarity,
        seconds,
    )
}
#[cfg(test)]
#[path = "../../../tests/linux/capture_service.rs"]
mod tests;
