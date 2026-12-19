//! Render only the dedicated account policy; never replace unrelated host tables.
use super::configuration::{home_networks, public_address};
use crate::{
    application::ports::deployment::{DeploymentHost, DeploymentRepository},
    domain::deployment::*,
    Result,
};
use std::{net::IpAddr, path::Path};

pub fn install<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    networks: &[String],
    providers: &[IpAddr],
    output: &Path,
) -> Result<()> {
    if host.effective_uid() != 0 {
        return Err("Run firewall installation as root".into());
    }
    let accounts = [
        host.account("fambuddy-hub")?,
        host.account("fambuddy-agent")?,
        host.account("fambuddy-capture")?,
    ];
    let body = rules(&accounts, networks, providers, &[])?;
    repository.private_file(&PrivateFile {
        path: output.to_owned(),
        body: body.into_bytes(),
        owner: host.account("root")?,
        mode: 0o600,
    })
}
pub fn rules(
    accounts: &[Account; 3],
    networks: &[String],
    providers: &[IpAddr],
    media: &[TurnEndpoint],
) -> Result<String> {
    let [hub, agent, capture] = accounts;
    if accounts.iter().any(|a| a.uid == 0)
        || hub.uid == agent.uid
        || hub.uid == capture.uid
        || agent.uid == capture.uid
    {
        return Err("Distinct dedicated non-root service accounts are required".into());
    }
    if providers.is_empty() || providers.iter().any(|ip| !public_address(*ip)) {
        return Err("Explicit public provider addresses are required".into());
    }
    let lans = home_networks(networks)?;
    let mut lines = vec![
        "table inet fambuddy {}".into(),
        "flush table inet fambuddy".into(),
        "table inet fambuddy {".into(),
        "  chain input {".into(),
        "    type filter hook input priority -10; policy accept;".into(),
        "    iifname \"lo\" tcp dport 5443 accept".into(),
    ];
    for net in &lans {
        lines.push(format!(
            "    {} saddr {net} tcp dport 5443 accept",
            if net.addr().is_ipv4() { "ip" } else { "ip6" }
        ));
    }
    lines.extend([
        // Reject, not drop: a client on an address this rule does not admit then
        // fails at once instead of stalling for a full TCP timeout. A silent drop
        // is what turned an address-family mismatch into an undiagnosable hang.
        "    tcp dport 5443 reject with icmpx type port-unreachable".into(),
        "  }".into(),
        "  chain output {".into(),
        "    type filter hook output priority -10; policy accept;".into(),
        format!("    meta skuid {} drop", capture.uid),
        // Only the hub may ask the on-device AI (docs/local-ai.md).
        format!(
            "    meta skuid {} oifname \"lo\" ip daddr {} tcp dport {} accept",
            hub.uid,
            crate::domain::local_ai::HOST,
            crate::domain::local_ai::PORT
        ),
        format!(
            "    oifname \"lo\" tcp dport {} drop",
            crate::domain::local_ai::PORT
        ),
        format!(
            "    meta skuid {} oifname \"lo\" tcp dport 5443 accept",
            agent.uid
        ),
        format!(
            "    meta skuid {} ct direction reply ct state established accept",
            hub.uid
        ),
    ]);
    for net in &lans {
        let family = if net.addr().is_ipv4() { "ip" } else { "ip6" };
        let multicast = if net.addr().is_ipv4() {
            "224.0.0.251"
        } else {
            "ff02::fb"
        };
        lines.push(format!(
            "    meta skuid {} {family} daddr {net} udp dport 1024-65535 accept",
            agent.uid
        ));
        lines.push(format!(
            "    meta skuid {} {family} daddr {multicast} udp dport 5353 accept",
            agent.uid
        ));
    }
    for endpoint in media {
        if !public_address(endpoint.address) || endpoint.port == 0 {
            return Err("Invalid pinned media endpoint".into());
        }
        let family = if endpoint.address.is_ipv4() {
            "ip"
        } else {
            "ip6"
        };
        lines.push(format!(
            "    meta skuid {} {family} daddr {} {} dport {} accept",
            agent.uid,
            endpoint.address,
            endpoint.transport.name(),
            endpoint.port
        ));
    }
    lines.push(format!("    meta skuid {} drop", agent.uid));
    for address in providers {
        lines.push(format!(
            "    meta skuid {} {} daddr {address} tcp dport 443 accept",
            hub.uid,
            if address.is_ipv4() { "ip" } else { "ip6" }
        ));
    }
    lines.extend([
        format!("    meta skuid {} drop", hub.uid),
        "  }".into(),
        "}".into(),
        String::new(),
    ]);
    Ok(lines.join("\n"))
}
