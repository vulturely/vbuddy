use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixListener,
};
#[test]
fn capture_ipc_requires_one_bounded_json_response_and_reports_peer_errors() {
    for (response, accepted, action) in [
        (b"{\"ok\":true}\n".as_slice(), true, "wake"),
        (b"{\"error\":null}\n", false, "settings"),
        (b"not json\n", false, "settings"),
        (b"{}", false, "settings"),
        (b"", false, "settings"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let socket = root.path().join("ipc.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let body = response.to_vec();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream).read_line(&mut line).unwrap();
            stream.write_all(&body).unwrap();
        });
        assert_eq!(
            request(&socket, &serde_json::json!({"action":action})).is_ok(),
            accepted
        );
        server.join().unwrap();
    }
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("ipc.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        assert!(bytes.is_empty());
    });
    assert!(request(
        &socket,
        &serde_json::json!({"action":"submit","text":"x".repeat(360001)})
    )
    .is_err());
    server.join().unwrap();
    assert!(request(&root.path().join("absent"), &Value::Null).is_err());
    let (a, _b) = UnixStream::pair().unwrap();
    assert_eq!(peer_uid(&a).unwrap(), unsafe { libc::geteuid() });
    let descriptor: std::os::fd::OwnedFd = std::fs::File::open("/dev/null").unwrap().into();
    let not_a_socket = UnixStream::from(descriptor);
    assert!(peer_uid(&not_a_socket).is_err());
}
