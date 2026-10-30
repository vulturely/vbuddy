use super::audio::{reap, AudioLease};
use crate::domain::configuration::Configuration;
use std::{
    io::Read,
    os::fd::AsRawFd,
    process::{Child, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};
pub struct Microphone {
    child: Child,
    output: ChildStdout,
    _lease: AudioLease,
}
impl Microphone {
    pub fn open(config: &Configuration) -> crate::Result<Option<Self>> {
        Self::open_program(config, std::path::Path::new("arecord"))
    }
    fn open_program(
        config: &Configuration,
        program: &std::path::Path,
    ) -> crate::Result<Option<Self>> {
        let Some(lease) = AudioLease::acquire(
            &config.socket,
            false,
            Instant::now() + Duration::from_millis(50),
            &|| true,
        )?
        else {
            return Ok(None);
        };
        let mut command = Command::new(program);
        command
            .args([
                "-q",
                "-D",
                &config.microphone,
                "-t",
                "raw",
                "-f",
                "S16_LE",
                "-r",
                "16000",
                "-c",
                "1",
            ])
            .stdout(Stdio::piped())
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        lease.inherit(&mut command);
        let mut child = command.spawn()?;
        let output = child.stdout.take().ok_or("Microphone output unavailable")?;
        Ok(Some(Self {
            child,
            output,
            _lease: lease,
        }))
    }
    pub fn read(&mut self) -> crate::Result<Option<Vec<u8>>> {
        let mut descriptor = libc::pollfd {
            fd: self.output.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut descriptor, 1, 250) };
        if ready < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if ready == 0 {
            return Ok(None);
        }
        let mut buffer = vec![0; 3200];
        let size = self.output.read(&mut buffer)?;
        if size == 0 || !size.is_multiple_of(2) {
            return Err("Invalid microphone audio".into());
        }
        buffer.truncate(size);
        Ok(Some(buffer))
    }
}
impl Drop for Microphone {
    fn drop(&mut self) {
        let _ = reap(&mut self.child);
    }
}

#[cfg(test)]
#[path = "../../tests/linux/capture.rs"]
mod tests;
