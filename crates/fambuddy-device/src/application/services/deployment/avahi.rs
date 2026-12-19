//! mDNS advertises only the address family the gateway actually serves.
//!
//! The gateway is IPv4-only by contract: `home_networks` admits private IPv4
//! ranges, `local_ipv4` requires the device's address to sit in one, and the hub
//! binds an IPv4 socket. A home with ISP-provided IPv6 also gives the device a
//! global IPv6 address, and Avahi then publishes an AAAA record for it. A parent
//! app that prefers IPv6 - macOS does - connects to that address, the firewall
//! has no rule admitting a globally routable source and drops the packets, and
//! the app stalls for a full TCP timeout instead of failing over to IPv4. It
//! shows no devices and no error.
//!
//! Publishing only what we serve removes the mismatch at its source. The
//! alternative, admitting the ISP-delegated IPv6 prefix, would move the security
//! boundary from the home router's NAT to its inbound firewall, so it is not a
//! change to make silently.

use crate::{
    application::ports::deployment::{DeploymentHost, DeploymentRepository},
    domain::deployment::*,
    Result,
};

/// Relative to `InstallationPaths::system`, as the polkit rule in `screen` is.
pub const CONFIG: &str = "etc/avahi/avahi-daemon.conf";

/// The static service file Avahi reads, also relative to `InstallationPaths::system`.
pub const SERVICE: &str = "etc/avahi/services/fambuddy.service";

/// What the device advertises, so a parent's app can find it without being told an
/// address.
///
/// The TXT record carries a protocol version and nothing else. No family or device id,
/// no certificate fingerprint, no setup code: anyone on the network can read a mDNS
/// announcement, and discovery may fill in an address without authenticating anything.
///
/// `protocol="ipv4"` holds this service to the family the gateway actually serves, even
/// if a package upgrade restored the daemon's own defaults before `ipv4_only` runs again.
///
/// Avahi publishes it under its own uid, which is why advertising needs no firewall
/// change: only the agent's uid may reach `224.0.0.251:5353`, and opening that for the
/// hub would be a worse trade than letting the daemon that already has it do the work.
pub const SERVICE_FILE: &str = concat!(
    "<?xml version=\"1.0\" standalone='no'?>\n",
    "<!DOCTYPE service-group SYSTEM \"avahi-service.dtd\">\n",
    "<!-- Written by FamBuddy; changes are replaced on upgrade. -->\n",
    "<service-group>\n",
    "  <name replace-wildcards=\"yes\">FamBuddy on %h</name>\n",
    "  <service protocol=\"ipv4\">\n",
    "    <type>_fambuddy._tcp</type>\n",
    "    <port>5443</port>\n",
    "    <txt-record>v=1</txt-record>\n",
    "  </service>\n",
    "</service-group>\n"
);

/// The settings that keep Avahi on IPv4, by the section that must hold them.
const REQUIRED: [(&str, &[(&str, &str)]); 2] = [
    ("server", &[("use-ipv4", "yes"), ("use-ipv6", "no")]),
    ("publish", &[("publish-aaaa-on-ipv4", "no")]),
];

fn section_of(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .map(str::trim)
}

/// The setting a line assigns, whether it is live or commented out. Avahi ships
/// its defaults commented, so `#use-ipv6=yes` has to be rewritten too rather
/// than left behind as a contradicting comment.
fn key_of(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let body = trimmed.strip_prefix('#').unwrap_or(trimmed).trim_start();
    body.split_once('=').map(|(key, _)| key.trim())
}

/// Rewrites `avahi-daemon.conf` to publish IPv4 only, preserving every other
/// setting, comment and section. Idempotent: applying it to its own output
/// returns that output unchanged.
pub fn ipv4_only(existing: &str) -> String {
    let mut output: Vec<String> = Vec::new();
    let mut seen_sections: Vec<&str> = Vec::new();
    let mut current: Option<&str> = None;
    // Settings still to write for the section being walked.
    let mut pending: Vec<(&str, &str)> = Vec::new();

    let flush = |output: &mut Vec<String>, pending: &mut Vec<(&str, &str)>| {
        for (key, value) in pending.drain(..) {
            output.push(format!("{key}={value}"));
        }
    };

    for line in existing.lines() {
        if let Some(name) = section_of(line) {
            // Close the previous section before opening this one.
            flush(&mut output, &mut pending);
            current = Some(name);
            seen_sections.push(name);
            pending = REQUIRED
                .iter()
                .find(|(section, _)| *section == name)
                .map(|(_, settings)| settings.to_vec())
                .unwrap_or_default();
            output.push(line.to_string());
            continue;
        }
        // Inside a section we own, a line assigning one of our settings is
        // replaced by the required value; anything else is kept verbatim.
        if current.is_some() {
            if let Some(key) = key_of(line) {
                if let Some(index) = pending.iter().position(|(name, _)| *name == key) {
                    let (name, value) = pending.remove(index);
                    output.push(format!("{name}={value}"));
                    continue;
                }
                // Already written on an earlier pass: drop the stale duplicate.
                if REQUIRED.iter().any(|(section, settings)| {
                    Some(*section) == current && settings.iter().any(|(name, _)| *name == key)
                }) {
                    continue;
                }
            }
        }
        output.push(line.to_string());
    }
    flush(&mut output, &mut pending);

    // A section the file never declared still has to carry its settings.
    for (section, settings) in REQUIRED {
        if seen_sections.contains(&section) {
            continue;
        }
        output.push(format!("[{section}]"));
        for (key, value) in settings {
            output.push(format!("{key}={value}"));
        }
    }
    let mut text = output.join("\n");
    text.push('\n');
    text
}

/// Whether an installed configuration still publishes IPv4 only. Used after an
/// upgrade, where a package may have restored the distribution's defaults.
pub fn is_ipv4_only(existing: &str) -> bool {
    let mut current: Option<&str> = None;
    let mut satisfied = 0;
    for line in existing.lines() {
        if let Some(name) = section_of(line) {
            current = Some(name);
            continue;
        }
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        for (section, settings) in REQUIRED {
            if Some(section) != current {
                continue;
            }
            for (name, required) in settings {
                if key.trim() == *name && value.trim() == *required {
                    satisfied += 1;
                }
            }
        }
    }
    satisfied == REQUIRED.iter().map(|(_, s)| s.len()).sum::<usize>()
}

/// Pins mDNS to IPv4, publishes the gateway's service, and reloads Avahi so both take
/// effect now.
///
/// Rewrites the installed configuration in place, so a distribution's other
/// settings survive; a file we have already pinned is left byte-identical.
pub fn configure<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
) -> Result<()> {
    let root = host.account("root")?;
    let path = repository.paths().system.join(CONFIG);
    // A missing file means Avahi is not configured here yet; writing the pinned
    // settings now keeps a later install correct by construction.
    let existing = repository.text(&path).unwrap_or_default();
    let pinned = ipv4_only(&existing);
    if pinned != existing {
        repository.write_file(&PrivateFile {
            path,
            body: pinned.into_bytes(),
            owner: root,
            mode: 0o644,
        })?;
    }
    // Idempotent for the same reason: an unchanged file is left alone, so an upgrade
    // does not restart the daemon over a byte-identical write.
    let service = repository.paths().system.join(SERVICE);
    if repository.text(&service).as_deref().unwrap_or_default() != SERVICE_FILE {
        repository.write_file(&PrivateFile {
            path: service,
            body: SERVICE_FILE.into(),
            owner: root,
            mode: 0o644,
        })?;
    }
    // Without the daemon there is nothing to reload, and a fresh image may not
    // have it yet. The configuration above is still written for when it lands.
    if host.available("avahi-daemon") {
        host.run(
            &CommandSpec::new("systemctl")
                .arg("restart")
                .arg("avahi-daemon")
                .with_timeout(30),
        )?;
    }
    Ok(())
}
