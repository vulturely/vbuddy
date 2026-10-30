//! A live player that closes its input before publishing readiness.
#[cfg(all(feature = "linux", target_os = "linux"))]
fn main() {
    use std::os::fd::{FromRawFd, OwnedFd};
    // This process owns the sole inherited stdin reader. No shell keeps a backup.
    drop(unsafe { OwnedFd::from_raw_fd(0) });
    let marker = std::env::current_exe().unwrap().with_extension("ready");
    std::fs::write(marker, b"closed").unwrap();
    std::thread::sleep(std::time::Duration::from_secs(60));
}
