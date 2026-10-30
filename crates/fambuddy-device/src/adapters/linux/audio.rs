use crate::domain::configuration::Configuration;
use std::{
    fs::{File, OpenOptions},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub struct AudioLease(File);
impl AudioLease {
    pub fn initialize(socket: &Path) -> crate::Result<()> {
        let path = lock_path(socket)?;
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o660)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
        {
            Ok(file) => {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o660))?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err("Invalid runtime audio lease".into());
        }
        Ok(())
    }
    pub fn acquire(
        socket: &Path,
        exclusive: bool,
        deadline: Instant,
        authorized: &dyn Fn() -> bool,
    ) -> crate::Result<Option<Self>> {
        let file = OpenOptions::new()
            .read(true)
            .write(exclusive)
            .custom_flags(libc::O_NOFOLLOW)
            .open(lock_path(socket)?)?;
        if !file.metadata()?.is_file() {
            return Err("Invalid audio lock".into());
        }
        loop {
            if !authorized() || Instant::now() >= deadline {
                return Ok(None);
            }
            let result = unsafe {
                libc::flock(
                    file.as_raw_fd(),
                    (if exclusive {
                        libc::LOCK_EX
                    } else {
                        libc::LOCK_SH
                    }) | libc::LOCK_NB,
                )
            };
            if result == 0 {
                return Ok(Some(Self(file)));
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::WouldBlock {
                return Err(error.into());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    pub fn inherit(&self, command: &mut Command) {
        use std::os::unix::process::CommandExt;
        let fd = self.0.as_raw_fd();
        let parent = unsafe { libc::getpid() };
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(std::io::Error::other("Audio parent exited before spawn"));
                }
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
}
fn lock_path(socket: &Path) -> crate::Result<PathBuf> {
    Ok(socket
        .parent()
        .ok_or("Socket has no parent")?
        .join("audio.lock"))
}
pub fn reap(child: &mut Child) -> crate::Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    let until = Instant::now() + Duration::from_millis(250);
    while Instant::now() < until {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(10));
    }
    child.kill()?;
    let until = Instant::now() + Duration::from_millis(250);
    while Instant::now() < until {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Err("Audio child did not reap after kill".into())
}
pub fn speak(
    config: &Configuration,
    text: &str,
    deadline: Instant,
    authorized: &dyn Fn() -> bool,
    started: &dyn Fn(),
) -> crate::Result<bool> {
    let programs = SpeechPrograms {
        voice: std::env::current_exe()?,
        player: PathBuf::from("aplay"),
    };
    synthesize(config, text, deadline, authorized, started, &programs)
}
struct SpeechPrograms {
    voice: PathBuf,
    player: PathBuf,
}
fn synthesize(
    config: &Configuration,
    text: &str,
    deadline: Instant,
    authorized: &dyn Fn() -> bool,
    started: &dyn Fn(),
    programs: &SpeechPrograms,
) -> crate::Result<bool> {
    use std::io::Write;
    if !authorized() || text.is_empty() || text.len() > 8000 {
        return Ok(false);
    }
    let Some(lease) = AudioLease::acquire(
        &config.socket,
        true,
        deadline.min(Instant::now() + Duration::from_secs(2)),
        authorized,
    )?
    else {
        return Ok(false);
    };
    let mut synthesis = Command::new(&programs.voice);
    synthesis
        .args(["synthesize", "--model"])
        .arg(&config.voice_model)
        .arg("--espeak-data")
        .arg(&config.espeak_data)
        .arg("--volume")
        .arg(super::volume::level().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    lease.inherit(&mut synthesis);
    let mut voice = synthesis.spawn()?;
    let result = (|| {
        if !authorized() {
            return Ok(false);
        }
        voice
            .stdin
            .take()
            .ok_or("Missing synthesis input")?
            .write_all(text.as_bytes())?;
        if !authorized() {
            return Ok(false);
        }
        let mut playback = Command::new(&programs.player);
        playback
            .args([
                "-q",
                "-D",
                &config.speaker,
                "-t",
                "raw",
                "-f",
                "S16_LE",
                "-r",
                "22050",
                "-c",
                "1",
            ])
            .stdin(voice.stdout.take().ok_or("Missing synthesis output")?)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        lease.inherit(&mut playback);
        let mut player = playback.spawn()?;
        if authorized() {
            started();
        }
        let completed = (|| {
            while Instant::now() < deadline && authorized() {
                if let Some(status) = player.try_wait()? {
                    if !status.success() {
                        return Ok(false);
                    }
                    while Instant::now() < deadline && authorized() {
                        if let Some(status) = voice.try_wait()? {
                            return Ok(status.success() && authorized());
                        }
                        thread::sleep(Duration::from_millis(20));
                    }
                    return Ok(false);
                }
                thread::sleep(Duration::from_millis(20));
            }
            Ok(false)
        })();
        let cleanup = reap(&mut player);
        cleanup?;
        completed
    })();
    let cleanup = reap(&mut voice);
    cleanup?;
    result
}

#[derive(Default)]
pub struct LivePlayer {
    child: Option<Child>,
    lease: Option<AudioLease>,
}
impl LivePlayer {
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = reap(&mut child);
        }
        self.lease = None;
    }
    pub fn play(&mut self, config: &Configuration, pcm: &[u8]) -> crate::Result<()> {
        self.play_program(config, pcm, Path::new("aplay"))
    }
    fn play_program(
        &mut self,
        config: &Configuration,
        pcm: &[u8],
        program: &Path,
    ) -> crate::Result<()> {
        use std::io::Write;
        if pcm.is_empty() || pcm.len() > 4096 || !pcm.len().is_multiple_of(2) {
            return Err("Invalid live audio".into());
        }
        if self
            .child
            .as_mut()
            .is_some_and(|child| child.try_wait().ok().flatten().is_some())
        {
            self.stop();
        }
        if self.child.is_none() {
            let lease = AudioLease::acquire(
                &config.socket,
                false,
                Instant::now() + Duration::from_millis(50),
                &|| true,
            )?
            .ok_or("Audio busy")?;
            let mut command = Command::new(program);
            command
                .args([
                    "-q",
                    "-D",
                    &config.speaker,
                    "-t",
                    "raw",
                    "-f",
                    "S16_LE",
                    "-r",
                    "16000",
                    "-c",
                    "1",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            lease.inherit(&mut command);
            self.child = Some(command.spawn()?);
            let fd = self
                .child
                .as_ref()
                .and_then(|child| child.stdin.as_ref())
                .ok_or("Live audio input unavailable")?
                .as_raw_fd();
            if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            self.lease = Some(lease);
        }
        let mut pcm = pcm.to_vec();
        crate::domain::volume::scale(&mut pcm, super::volume::level());
        self.child
            .as_mut()
            .and_then(|c| c.stdin.as_mut())
            .ok_or("Live audio unavailable")?
            .write_all(&pcm)?;
        Ok(())
    }
}
impl Drop for LivePlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
#[path = "../../tests/linux/audio.rs"]
mod tests;
