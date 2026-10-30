use serde_json::Value;
use std::{os::unix::net::UnixStream, path::Path, time::Duration};
pub fn request(socket: &Path, value: &Value) -> crate::Result<Value> {
    let timeout = Duration::from_secs(
        if value.get("action").and_then(Value::as_str) == Some("wake") {
            12
        } else {
            3
        },
    );
    let deadline = std::time::Instant::now() + timeout;
    let mut stream = super::unix::connect(socket, deadline)?;
    let mut body = serde_json::to_vec(value)?;
    if body.len() > 360000 {
        return Err("Capture request too large".into());
    }
    body.push(b'\n');
    super::unix::write_all(&mut stream, &body, deadline)?;
    let result = super::unix::read_line(&mut stream, 262144, deadline)?;
    let value: Value = serde_json::from_slice(&result)?;
    if value.get("error").is_some() {
        return Err("Capture denied".into());
    }
    Ok(value)
}
pub fn peer_uid(stream: &UnixStream) -> crate::Result<u32> {
    use std::os::fd::AsRawFd;
    let mut credential: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let status = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credential as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    if status != 0 || length as usize != std::mem::size_of::<libc::ucred>() {
        return Err("Capture peer unavailable".into());
    }
    Ok(credential.uid)
}

#[cfg(test)]
#[path = "../../tests/linux/ipc.rs"]
mod tests;
