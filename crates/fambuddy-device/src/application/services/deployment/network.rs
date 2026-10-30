//! Resolve installation inputs before provisioning; upgrades retain their trusted LANs.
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

pub fn provision<H: DeploymentHost>(
    host: &H,
    options: &ProvisionOptions,
) -> Result<ProvisionOptions> {
    let mut resolved = options.clone();
    if resolved.address.is_empty() || resolved.lan.is_empty() {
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
        for interface in interfaces {
            let selected = if let Some(name) = &resolved.interface {
                name == &interface.ifname
            } else {
                interface.link_type.as_deref() == Some("ether")
                    && interface.linkinfo.is_none()
                    && routes
                        .iter()
                        .any(|route| route.dev.as_ref() == Some(&interface.ifname))
            };
            if !selected {
                continue;
            }
            for address in interface.addr_info {
                let network = Ipv4Net::new(address.local.parse()?, address.prefixlen)?
                    .trunc()
                    .to_string();
                if address.scope != "global"
                    || configuration::local_ipv4(&address.local, &network).is_err()
                {
                    continue;
                }
                if !resolved.address.is_empty() && resolved.address != address.local {
                    continue;
                }
                if !resolved.lan.is_empty() && resolved.lan != network {
                    continue;
                }
                candidates.push((interface.ifname.clone(), address.local, network));
            }
        }
        candidates.sort();
        candidates.dedup();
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
        let sandbox = repository.text(&root.join("media-sandbox.conf"))?;
        let allowed = sandbox
            .lines()
            .find_map(|line| line.strip_prefix("IPAddressAllow="))
            .ok_or("Installed LAN settings missing; supply --lan")?;
        for value in allowed.split_whitespace() {
            if configuration::home_networks(&[value.to_owned()]).is_ok() {
                resolved.networks.push(value.to_owned());
            }
        }
    }
    configuration::home_networks(&resolved.networks)?;
    Ok(resolved)
}
