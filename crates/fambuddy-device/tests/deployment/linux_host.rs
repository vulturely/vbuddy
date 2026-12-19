//! The native administrator host's failure paths: commands that cannot start, read or
//! write, and records or hosts that do not resolve.
use super::*;
use fambuddy_device::adapters::linux::provision::{self as adapter, LinuxDeploymentHost};

#[test]
fn administrator_commands_report_failures_to_start_read_or_write() {
    let host = LinuxDeploymentHost;
    // A program that is not installed never starts.
    assert!(host
        .run(&CommandSpec::new("/nonexistent/fambuddy-test-program"))
        .is_err());
    // A command that exits without reading its input: the unread input is an error,
    // even though the command itself succeeded.
    let mut ignored = CommandSpec::new("true");
    ignored.stdin = Some(vec![0; 4 * 1024 * 1024]);
    assert!(host.run(&ignored).is_err());
    // Diagnostics are bounded like output.
    let error = host
        .run(
            &CommandSpec::new("sh")
                .arg("-c")
                .arg("head -c 262145 /dev/zero >&2"),
        )
        .unwrap_err();
    assert!(error.to_string().contains("exceeded"), "{error}");
}

#[test]
fn account_names_resolve_only_to_their_own_record_and_hosts_must_exist() {
    let host = LinuxDeploymentHost;
    // `getent passwd 0` answers with root's record, which is not an account named "0".
    let error = host.account("0").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Invalid dedicated account record"),
        "{error}"
    );
    assert!(host.resolve("", 443, Transport::Tcp).is_err());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    assert!(adapter::tcp_probe("127.0.0.1", port).is_err());
}
