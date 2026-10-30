use crate::Result;
use std::{
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::Path,
    thread,
    time::{Duration, Instant},
};
// Linux nonblocking AF_UNIX connect returns EAGAIN when the accept queue is full.
// A blocking connect has no SO_SNDTIMEO until after connection, so bound retries
// before turning this owned socket back into blocking read/write mode.
pub fn connect(path: &Path, deadline: Instant) -> Result<UnixStream> {
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.is_empty() || bytes.contains(&0) || bytes.len() >= address.sun_path.len() {
        return Err("Invalid Unix socket path".into());
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (target, source) in address.sun_path.iter_mut().zip(bytes) {
        *target = *source as libc::c_char;
    }
    // SAFETY: socket() returns a fresh descriptor; OwnedFd closes every error path.
    let descriptor = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if descriptor < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let descriptor = unsafe { OwnedFd::from_raw_fd(descriptor) };
    loop {
        // SAFETY: address is a correctly initialized, bounded Linux sockaddr_un.
        let result = unsafe {
            libc::connect(
                descriptor.as_raw_fd(),
                (&address as *const libc::sockaddr_un).cast(),
                std::mem::size_of_val(&address) as libc::socklen_t,
            )
        };
        if result == 0 {
            let stream = UnixStream::from(descriptor);
            stream.set_nonblocking(false)?;
            return Ok(stream);
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::WouldBlock {
            return Err(error.into());
        }
        let left = remaining(deadline)?;
        thread::sleep(left.min(Duration::from_millis(5)));
    }
}
pub fn remaining(deadline: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| "Unix IPC deadline exceeded".into())
}

pub fn write_all(stream: &mut UnixStream, mut bytes: &[u8], deadline: Instant) -> Result<()> {
    while !bytes.is_empty() {
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        let size = stream.write(bytes)?;
        if size == 0 {
            return Err("Unix IPC write closed".into());
        }
        bytes = &bytes[size..];
    }
    Ok(())
}
pub fn read_line(stream: &mut UnixStream, limit: usize, deadline: Instant) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let size = stream.read(&mut chunk)?;
        if size == 0 {
            return Err("Incomplete Unix IPC message".into());
        }
        body.extend_from_slice(&chunk[..size]);
        if body.len() > limit {
            return Err("Unix IPC message too large".into());
        }
        if let Some(end) = body.iter().position(|b| *b == b'\n') {
            if body[end + 1..].iter().any(|b| !b.is_ascii_whitespace()) {
                return Err("Unexpected Unix IPC data".into());
            }
            body.truncate(end + 1);
            return Ok(body);
        }
    }
}
