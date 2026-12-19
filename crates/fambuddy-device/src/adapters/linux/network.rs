//! Wi-Fi through NetworkManager's `nmcli`. Reading status and nearby networks needs
//! no privilege; joining needs the narrow polkit rule the installer adds for the
//! agent user. Passwords go to `nmcli --ask` on stdin, never into process arguments.
use crate::{
    application::ports::network::NetworkControl,
    domain::network::{valid_ssid, Internet, NetworkStatus, WifiNetwork, MAX_NETWORKS},
};
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const READ_WAIT: Duration = Duration::from_secs(10);
const JOIN_WAIT: Duration = Duration::from_secs(45);

pub struct Nmcli {
    pub program: PathBuf,
}
impl Default for Nmcli {
    fn default() -> Self {
        Self {
            program: PathBuf::from("nmcli"),
        }
    }
}
impl Nmcli {
    fn run(&self, args: &[&str], input: Option<&str>, wait: Duration) -> crate::Result<String> {
        let mut child = Command::new(&self.program)
            .args(args)
            .env("LC_ALL", "C")
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(input) = input {
            let mut stdin = child
                .stdin
                .take()
                .ok_or("Network manager input unavailable")?;
            stdin.write_all(input.as_bytes())?;
        }
        let mut stdout = child
            .stdout
            .take()
            .ok_or("Network manager output unavailable")?;
        let reader = thread::spawn(move || {
            let mut output = Vec::new();
            let _ = stdout.by_ref().take(64 * 1024).read_to_end(&mut output);
            output
        });
        let deadline = Instant::now() + wait;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Network manager did not answer in time".into());
            }
            thread::sleep(Duration::from_millis(50));
        };
        let output = reader.join().map_err(|_| "Network manager output failed")?;
        if !status.success() {
            return Err("Network manager refused".into());
        }
        Ok(String::from_utf8_lossy(&output).into_owned())
    }
}
impl NetworkControl for Nmcli {
    /// Asked of the network manager rather than read from a file, so this adapter keeps
    /// to one external system, and so a hostname changed at runtime is the one returned.
    fn hostname(&self) -> crate::Result<String> {
        Ok(self
            .run(&["-t", "general", "hostname"], None, READ_WAIT)?
            .trim()
            .to_owned())
    }
    fn status(&self) -> crate::Result<NetworkStatus> {
        let internet =
            internet(&self.run(&["-t", "-f", "CONNECTIVITY", "general"], None, READ_WAIT)?);
        let networks = self.run(
            &[
                "-t",
                "-f",
                "ACTIVE,SSID",
                "device",
                "wifi",
                "list",
                "--rescan",
                "no",
            ],
            None,
            READ_WAIT,
        )?;
        let ssid = networks
            .lines()
            .map(fields)
            .find(|fields| fields.first().map(String::as_str) == Some("yes"))
            .and_then(|fields| fields.get(1).cloned())
            // A name the screen's snapshot refuses would take the whole screen offline.
            .filter(|ssid| valid_ssid(ssid))
            .unwrap_or_default();
        Ok(NetworkStatus { ssid, internet })
    }
    fn scan(&self) -> crate::Result<Vec<WifiNetwork>> {
        Ok(networks(&self.run(
            &[
                "-t",
                "-f",
                "IN-USE,SSID,SIGNAL,SECURITY",
                "device",
                "wifi",
                "list",
                "--rescan",
                "auto",
            ],
            None,
            READ_WAIT,
        )?))
    }
    fn join(&self, ssid: &str, password: Option<&str>) -> crate::Result<()> {
        if !valid_ssid(ssid) {
            return Err("Invalid network name".into());
        }
        let input = password.map(|password| format!("{password}\n"));
        self.run(
            &["--wait", "30", "--ask", "device", "wifi", "connect", ssid],
            Some(input.as_deref().unwrap_or("")),
            JOIN_WAIT,
        )?;
        Ok(())
    }
}

/// `nmcli -t` fields: `:` separates them and `\` escapes `:` and `\` inside one.
pub fn fields(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut escaped = false;
    for character in line.chars() {
        match (escaped, character) {
            (false, '\\') => escaped = true,
            (false, ':') => fields.push(String::new()),
            (_, character) => {
                escaped = false;
                fields.last_mut().expect("one field").push(character);
            }
        }
    }
    fields
}

pub fn internet(report: &str) -> Internet {
    match report.trim() {
        "full" => Internet::Full,
        "limited" | "portal" => Internet::Limited,
        "none" => Internet::None,
        _ => Internet::Unknown,
    }
}

/// Nearby networks, strongest first, one entry per name.
pub fn networks(report: &str) -> Vec<WifiNetwork> {
    let mut found: Vec<WifiNetwork> = Vec::new();
    for line in report.lines() {
        let fields = fields(line);
        let [in_use, ssid, signal, security] = fields.as_slice() else {
            continue;
        };
        let Ok(signal) = signal.parse::<u8>() else {
            continue;
        };
        if !valid_ssid(ssid) || signal > 100 {
            continue;
        }
        let network = WifiNetwork {
            ssid: ssid.clone(),
            signal,
            secure: !security.trim().is_empty() && security.trim() != "--",
            active: in_use.trim() == "*",
        };
        match found.iter_mut().find(|known| known.ssid == network.ssid) {
            Some(known) => {
                known.active |= network.active;
                if network.signal > known.signal {
                    known.signal = network.signal;
                    known.secure = network.secure;
                }
            }
            None => found.push(network),
        }
    }
    found.sort_by(|a, b| b.active.cmp(&a.active).then(b.signal.cmp(&a.signal)));
    found.truncate(MAX_NETWORKS);
    found
}

#[cfg(test)]
#[path = "../../tests/linux/network.rs"]
mod tests;
