//! Resolve installation inputs before provisioning; upgrades retain their trusted LANs,
//! and an interactive upgrade also trusts the home network the device has moved to.
use super::configuration;
use crate::{
    application::ports::deployment::{DeploymentHost, DeploymentRepository},
    domain::deployment::{CommandSpec, ProvisionOptions, UpgradeOptions},
    Result,
};
use ipnet::Ipv4Net;
use serde::Deserialize;

#[derive(Deserialize)]
struct Route {
    dev: Option<String>,
}
#[derive(Deserialize)]
struct Interface {
    ifname: String,
    link_type: Option<String>,
    linkinfo: Option<serde_json::Value>,
    addr_info: Vec<Address>,
}
#[derive(Deserialize)]
struct Address {
    local: String,
    prefixlen: u8,
    scope: String,
}

/// The private IPv4 networks this device is on now, as `(interface, address, network)`:
/// on the chosen interface, or else on physical interfaces with a default route.
fn lan_candidates<H: DeploymentHost>(
    host: &H,
    interface: Option<&str>,
) -> Result<Vec<(String, String, String)>> {
    let routes: Vec<Route> = serde_json::from_slice(
        &host
            .run(
                &CommandSpec::new("ip")
                    .arg("-json")
                    .arg("-4")
                    .arg("route")
                    .arg("show")
                    .arg("default"),
            )?
            .stdout,
    )?;
    let interfaces: Vec<Interface> = serde_json::from_slice(
        &host
            .run(
                &CommandSpec::new("ip")
                    .arg("-details")
                    .arg("-json")
                    .arg("-4")
                    .arg("address")
                    .arg("show")
                    .arg("up"),
            )?
            .stdout,
    )?;
    let mut candidates = vec![];
    for found in interfaces {
        let selected = interface.map_or_else(
            || {
                found.link_type.as_deref() == Some("ether")
                    && found.linkinfo.is_none()
                    && routes
                        .iter()
                        .any(|route| route.dev.as_ref() == Some(&found.ifname))
            },
            |name| name == found.ifname,
        );
        if !selected {
            continue;
        }
        for address in found.addr_info {
            let network = Ipv4Net::new(address.local.parse()?, address.prefixlen)?
                .trunc()
                .to_string();
            if address.scope != "global"
                || configuration::local_ipv4(&address.local, &network).is_err()
            {
                continue;
            }
            candidates.push((found.ifname.clone(), address.local, network));
        }
    }
    candidates.sort();
    candidates.dedup();
    Ok(candidates)
}

pub fn provision<H: DeploymentHost>(
    host: &H,
    options: &ProvisionOptions,
) -> Result<ProvisionOptions> {
    let mut resolved = options.clone();
    if resolved.address.is_empty() || resolved.lan.is_empty() {
        let candidates: Vec<_> = lan_candidates(host, resolved.interface.as_deref())?
            .into_iter()
            .filter(|(_, address, network)| {
                (resolved.address.is_empty() || &resolved.address == address)
                    && (resolved.lan.is_empty() || &resolved.lan == network)
            })
            .collect();
        let index = match candidates.len() {
            0 => return Err("No active private LAN found; connect Ethernet/Wi-Fi or supply --interface (advanced: --address and --lan)".into()),
            1 => 0,
            _ => host.choose_network(&candidates.iter().map(|(name, address, network)| format!("{name}: {address} ({network})")).collect::<Vec<_>>())?,
        };
        let (_, address, network) = candidates.get(index).ok_or("Invalid network selection")?;
        resolved.address.clone_from(address);
        resolved.lan.clone_from(network);
    }
    configuration::local_ipv4(&resolved.address, &resolved.lan)?;
    if resolved.hostname.is_empty() {
        let output = host.run(&CommandSpec::new("hostname").arg("--short"))?;
        let name = std::str::from_utf8(&output.stdout)?.trim();
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
            return Err("Set a valid device hostname or supply --hostname".into());
        }
        resolved.hostname = format!("{name}.local");
    }
    Ok(resolved)
}

/// The home networks the installed device trusts (its media sandbox's allow list).
fn installed_networks<R: DeploymentRepository>(repository: &R) -> Result<Vec<String>> {
    let sandbox = repository.text(&repository.paths().root.join("media-sandbox.conf"))?;
    let allowed = sandbox
        .lines()
        .find_map(|line| line.strip_prefix("IPAddressAllow="))
        .ok_or("Installed LAN settings missing; supply --lan")?;
    Ok(allowed
        .split_whitespace()
        .filter(|value| configuration::home_networks(&[(*value).to_owned()]).is_ok())
        .map(str::to_owned)
        .collect())
}

/// For an interactive upgrade on the device: the installed home networks, plus the one
/// the device is on now when it moved (named in the second value). Someone at the device
/// runs it, as for a fresh install; the unattended updater keeps only installed networks.
/// When the current network cannot be read, or there is more than one, nothing is added.
pub fn followed_networks<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    interface: Option<&str>,
) -> Result<(Vec<String>, Option<String>)> {
    let mut networks = installed_networks(repository)?;
    let current = match lan_candidates(host, interface) {
        Ok(candidates) if candidates.len() == 1 => candidates.into_iter().next(),
        _ => None,
    };
    let Some((_, address, network)) = current else {
        return Ok((networks, None));
    };
    let Ok(address) = address.parse::<std::net::Ipv4Addr>() else {
        return Ok((networks, None));
    };
    let covered = networks.iter().any(|value| {
        value
            .parse::<Ipv4Net>()
            .is_ok_and(|trusted| trusted.contains(&address))
    });
    if covered {
        return Ok((networks, None));
    }
    networks.push(network.clone());
    Ok((networks, Some(network)))
}

pub fn upgrade<R: DeploymentRepository>(
    repository: &R,
    options: &UpgradeOptions,
) -> Result<UpgradeOptions> {
    let mut resolved = options.clone();
    let root = &repository.paths().root;
    if resolved.app_origin.is_empty() {
        let environment = repository.text(&root.join("hub.env"))?;
        resolved.app_origin = environment
            .lines()
            .find_map(|line| line.strip_prefix("FAMBUDDY_APP_ORIGINS="))
            .ok_or("Installed parent app origin missing; supply --app-origin")?
            .to_owned();
    }
    configuration::app_origin(&resolved.app_origin)?;
    if resolved.networks.is_empty() {
        resolved.networks = installed_networks(repository)?;
    }
    configuration::home_networks(&resolved.networks)?;
    Ok(resolved)
}
