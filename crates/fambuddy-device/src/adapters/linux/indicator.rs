//! Linux ACT LED lifecycle. The read-only status repository owns status-file access.
use crate::{
    application::services::deployment::verification::indicator_pattern,
    repositories::configuration::FileConfigurationRepository, Result,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};
static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_signal: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}
struct Led(PathBuf);
impl Led {
    fn show(&self, enabled: bool) -> Result<()> {
        std::fs::write(self.0.join("brightness"), if enabled { b"1" } else { b"0" })?;
        Ok(())
    }
}
impl Drop for Led {
    fn drop(&mut self) {
        let _ = self.show(false);
    }
}
pub fn run(status: &Path, led: &Path) -> Result<()> {
    STOP.store(false, Ordering::Relaxed);
    unsafe {
        libc::signal(libc::SIGINT, stop as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t);
    }
    let led = Led(led.to_owned());
    std::fs::write(led.0.join("trigger"), b"none")?;
    while !STOP.load(Ordering::Relaxed) {
        let record = FileConfigurationRepository.status_record(status)?;
        let (active, live) = indicator_pattern(
            record.as_ref().map(|(state, time)| (state.as_str(), *time)),
            SystemTime::now(),
        );
        led.show(active)?;
        std::thread::sleep(Duration::from_millis(if live { 150 } else { 500 }));
        if live {
            led.show(false)?;
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    Ok(())
}
