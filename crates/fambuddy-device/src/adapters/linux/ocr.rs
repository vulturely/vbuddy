//! The offline text reader for a photo of a page (docs/local-ai.md, "Reading with the
//! camera"): Tesseract with its English data (`tesseract-ocr`, `tesseract-ocr-eng`),
//! installed only where the installer found a camera. It runs once per photo inside the
//! capture process, whose unit gives it no network at all (`PrivateNetwork=yes`,
//! `RestrictAddressFamilies=AF_UNIX`, `IPAddressDeny=any`). The photo goes in on standard
//! input and the text comes out on standard output, so nothing is written to disk; the
//! reader also may not create files (`RLIMIT_FSIZE` 0), gets a cleared environment, one
//! thread, a memory and CPU limit, and is killed at a wall-clock limit, when its output
//! grows too long, or when the capture process dies.
use std::{
    io::{Read, Write},
    os::fd::AsRawFd,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// Where the installer's `tesseract-ocr` package puts the reader.
pub use crate::application::services::deployment::reading::PROGRAM;
/// The language data the installer adds (`tesseract-ocr-eng`).
pub const LANGUAGE: &str = "eng";

/// What one reading may use.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Wall-clock time, photo in to text out.
    pub time: Duration,
    /// Address space, in bytes.
    pub memory: u64,
    /// Text read back, in bytes.
    pub output: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(20),
            memory: 1024 * 1024 * 1024,
            output: 16 * 1024,
        }
    }
}

/// Tesseract, run as a bounded child process.
#[derive(Clone, Debug)]
pub struct Tesseract {
    pub program: PathBuf,
    pub limits: Limits,
}
impl Default for Tesseract {
    fn default() -> Self {
        Self {
            program: PROGRAM.into(),
            limits: Limits::default(),
        }
    }
}

impl Tesseract {
    /// The text on `photo` (a JPEG), as the reader wrote it.
    pub fn read(&self, photo: &[u8]) -> crate::Result<String> {
        let mut child = self.spawn()?;
        let mut input = child.stdin.take().ok_or("Missing reader input")?;
        let output = child.stdout.take().ok_or("Missing reader output")?;
        let deadline = Instant::now() + self.limits.time;
        let (text, status) = std::thread::scope(|scope| {
            // The pipe holds less than a photo: write while the reader reads. A killed
            // reader ends the write with an error, so the scope always ends.
            scope.spawn(move || {
                let _ = input.write_all(photo);
            });
            let text = collect(output, deadline, self.limits.output);
            if text.is_err() {
                let _ = child.kill();
            }
            (text, finish(&mut child, deadline))
        });
        let text = text?;
        if !status?.success() {
            return Err("Text reader failed".into());
        }
        Ok(String::from_utf8_lossy(&text).into_owned())
    }

    fn spawn(&self) -> crate::Result<Child> {
        use std::os::unix::process::CommandExt;
        let memory = self.limits.memory;
        let cpu = self.limits.time.as_secs().max(1);
        let parent = unsafe { libc::getpid() };
        let mut command = Command::new(&self.program);
        command
            .args(["stdin", "stdout", "-l", LANGUAGE])
            .env_clear()
            .env("OMP_THREAD_LIMIT", "1")
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // Only async-signal-safe calls between fork and exec: the kernel kills the reader
        // with the capture process, and limits what it may use.
        let limits = [
            (libc::RLIMIT_AS, memory),
            (libc::RLIMIT_CPU, cpu),
            (libc::RLIMIT_FSIZE, 0),
            (libc::RLIMIT_CORE, 0),
        ];
        unsafe {
            command.pre_exec(move || confine(parent, &limits));
        }
        Ok(command.spawn()?)
    }
}

/// The reader's confinement, run in the forked child before exec: killed when the
/// capture process dies (and refused if it already has), and held to `limits` as both the
/// soft and the hard value. Only async-signal-safe calls.
fn confine(
    parent: libc::pid_t,
    limits: &[(libc::__rlimit_resource_t, libc::rlim_t)],
) -> std::io::Result<()> {
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { libc::getppid() } != parent {
        return Err(std::io::Error::other("Text reader parent exited"));
    }
    for &(resource, value) in limits {
        let limit = libc::rlimit {
            rlim_cur: value,
            rlim_max: value,
        };
        if unsafe { libc::setrlimit(resource, &limit) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Everything the reader writes until it closes its output, within the deadline and at
/// most `limit` bytes.
fn collect(
    mut output: std::process::ChildStdout,
    deadline: Instant,
    limit: usize,
) -> crate::Result<Vec<u8>> {
    let mut text = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("Text reader timed out".into());
        }
        let mut descriptor = libc::pollfd {
            fd: output.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = i32::try_from(left.as_millis()).unwrap_or(i32::MAX).max(1);
        let ready = unsafe { libc::poll(&mut descriptor, 1, wait) };
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if ready == 0 {
            continue;
        }
        let size = output.read(&mut chunk)?;
        if size == 0 {
            return Ok(text);
        }
        if text.len() + size > limit {
            return Err("Text reader output too long".into());
        }
        text.extend_from_slice(&chunk[..size]);
    }
}

/// The reader's exit, waited for until the deadline, then killed and reaped.
fn finish(child: &mut Child, deadline: Instant) -> crate::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait()?;
            return Err("Text reader timed out".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
#[path = "../../tests/linux/ocr.rs"]
mod tests;
