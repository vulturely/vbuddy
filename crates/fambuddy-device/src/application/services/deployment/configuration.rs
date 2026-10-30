//! Preserve installed identity while deriving explicit, pinned network configuration.
use crate::{
    application::ports::deployment::{ConfigurationRepository, DeploymentHost},
    domain::deployment::*,
    Result,
};
use ipnet::IpNet;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr},
    path::Path,
};
use url::Url;

pub fn app_origin(value: &str) -> Result<String> {
    if value
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '*' | ',' | '"' | '\\' | '#' | '?'))
    {
        return Err("An exact HTTPS app origin is required".into());
    }
    let url = Url::parse(value)?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err("An exact HTTPS app origin is required".into());
    }
    Ok(url.origin().ascii_serialization())
}
pub fn relay_origin(value: &str) -> Result<String> {
    let origin = app_origin(value)?;
    if Url::parse(&origin)?.port().is_some_and(|port| port != 443) {
        return Err("Relay must use HTTPS port443".into());
    }
    Ok(origin)
}
pub fn home_networks(values: &[String]) -> Result<Vec<IpNet>> {
    let ranges: [IpNet; 4] = [
        "10.0.0.0/8".parse()?,
        "172.16.0.0/12".parse()?,
        "192.168.0.0/16".parse()?,
        "fc00::/7".parse()?,
    ];
    let networks = values
        .iter()
        .map(|s| s.parse::<IpNet>())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if networks.is_empty()
        || networks.iter().any(|network| {
            network.addr() != network.network()
                || !ranges.iter().any(|private| {
                    private.contains(&network.network())
                        && private.prefix_len() <= network.prefix_len()
                })
        })
    {
        return Err("Explicit private home-network ranges are required".into());
    }
    Ok(networks)
}
pub fn public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let denied = [
                "0.0.0.0/8",
                "10.0.0.0/8",
                "100.64.0.0/10",
                "127.0.0.0/8",
                "169.254.0.0/16",
                "172.16.0.0/12",
                "192.0.0.0/24",
                "192.0.2.0/24",
                "192.168.0.0/16",
                "198.18.0.0/15",
                "198.51.100.0/24",
                "203.0.113.0/24",
                "224.0.0.0/4",
                "240.0.0.0/4",
            ];
            !denied.iter().any(|n| {
                n.parse::<IpNet>()
                    .expect("constant network")
                    .contains(&IpAddr::from(ip))
            })
        }
        IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return public_address(IpAddr::V4(v4));
            }
            let address = IpAddr::V6(ip);
            let contains = |network: &str| {
                network
                    .parse::<IpNet>()
                    .expect("constant network")
                    .contains(&address)
            };
            let protocol_exception = [
                "2001:1::1/128",
                "2001:1::2/128",
                "2001:3::/32",
                "2001:4:112::/48",
                "2001:20::/28",
                "2001:30::/28",
            ]
            .iter()
            .any(|network| contains(network));
            "2000::/3"
                .parse::<IpNet>()
                .expect("constant network")
                .contains(&IpAddr::from(ip))
                && (!contains("2001::/23") || protocol_exception)
                && !["2001:db8::/32", "2002::/16", "3fff::/20"]
                    .iter()
                    .any(|network| contains(network))
        }
    }
}
fn pin<H: DeploymentHost>(
    host: &H,
    hostname: &str,
    port: u16,
    transport: Transport,
) -> Result<Vec<IpAddr>> {
    let addresses = host
        .resolve(hostname, port, transport)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    if addresses.is_empty() || addresses.iter().any(|ip| !public_address(*ip)) {
        return Err("Endpoints must resolve only to public addresses".into());
    }
    Ok(addresses.into_iter().collect())
}
pub fn configure_origin<H: DeploymentHost>(
    host: &H,
    environment: &mut Vec<String>,
    hosts: &mut String,
    origin: &str,
    variable: &str,
) -> Result<()> {
    if variable != "FAMBUDDY_RELAY_ORIGIN" {
        return Err("Unknown gateway origin".into());
    }
    let origin = relay_origin(origin)?;
    let url = Url::parse(&origin)?;
    let hostname = url.host_str().ok_or("Missing endpoint hostname")?;
    let addresses = pin(host, hostname, 443, Transport::Tcp)?;
    environment.retain(|line| !line.starts_with(&format!("{variable}=")));
    environment.push(format!("{variable}={origin}"));
    replace_pins(hosts, hostname, &addresses);
    Ok(())
}
/// Family AI vendors a FamBuddy holding its own key may call (fixed HTTPS endpoints).
pub const PROVIDER_HOSTS: [&str; 4] = [
    "api.openai.com",
    "api.anthropic.com",
    "api.x.ai",
    "generativelanguage.googleapis.com",
];
/// Pin every fixed vendor endpoint, replacing earlier pins so upgrades pick up new vendors.
/// A vendor that does not resolve, or resolves to a non-public address, is left unpinned,
/// so the hub cannot reach it, instead of failing setup for families that never use it.
pub fn pin_providers<H: DeploymentHost>(host: &H, hosts: &mut String) {
    for name in PROVIDER_HOSTS {
        let addresses = pin(host, name, 443, Transport::Tcp).unwrap_or_default();
        replace_pins(hosts, name, &addresses);
    }
}
/// Setup message for vendors left unpinned; empty when every vendor is reachable.
pub fn unpinned_providers(hosts: &str) -> String {
    let missing = PROVIDER_HOSTS
        .iter()
        .filter(|name| {
            !hosts.lines().any(|line| {
                line.split('#')
                    .next()
                    .unwrap_or_default()
                    .split_whitespace()
                    .skip(1)
                    .any(|word| word == **name)
            })
        })
        .copied()
        .collect::<Vec<_>>();
    if missing.is_empty() {
        String::new()
    } else {
        format!(
            " These AI services could not be reached safely and stay blocked until the next upgrade: {}.",
            missing.join(", ")
        )
    }
}
/// Drop the retired Vulture AI origin and its egress pins left by older installs.
fn remove_vulture_origin(environment: &mut Vec<String>, hosts: &mut String) {
    let host_of = |prefix: &str, environment: &[String]| {
        environment
            .iter()
            .find_map(|line| line.strip_prefix(prefix))
            .and_then(|origin| Url::parse(origin).ok())
            .and_then(|url| url.host_str().map(str::to_owned))
    };
    let retired = host_of("FAMBUDDY_VULTURE_ORIGIN=", environment);
    let relay = host_of("FAMBUDDY_RELAY_ORIGIN=", environment);
    environment.retain(|line| !line.starts_with("FAMBUDDY_VULTURE_ORIGIN="));
    if let Some(name) = retired {
        if relay.as_deref() != Some(name.as_str()) && !PROVIDER_HOSTS.contains(&name.as_str()) {
            replace_pins(hosts, &name, &[]);
        }
    }
}
fn replace_pins(hosts: &mut String, hostname: &str, addresses: &[IpAddr]) {
    let mut lines = hosts
        .lines()
        .filter(|line| {
            !line
                .split('#')
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .skip(1)
                .any(|word| word == hostname)
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    lines.extend(addresses.iter().map(|ip| format!("{ip} {hostname}")));
    *hosts = lines.join("\n") + "\n";
}
pub fn configure_turn<H: DeploymentHost>(
    host: &H,
    values: &[String],
    hosts: &mut String,
) -> Result<(Vec<String>, Vec<TurnEndpoint>)> {
    let mut urls = vec![];
    for value in values {
        if !urls.contains(value) {
            urls.push(value.clone())
        }
    }
    if !(1..=4).contains(&urls.len()) {
        return Err("One to four TURN URLs are required".into());
    }
    let mut pins: BTreeMap<String, BTreeSet<IpAddr>> = BTreeMap::new();
    let mut endpoints = BTreeSet::new();
    for value in &urls {
        if value.len() > 512
            || value
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '/' | '#' | '@'))
        {
            return Err("Invalid TURN URL".into());
        }
        let (scheme, rest) = value.split_once(':').ok_or("Invalid TURN URL")?;
        if !matches!(scheme, "turn" | "turns") {
            return Err("Only TURN URLs are supported".into());
        }
        let (authority, query) = rest
            .split_once('?')
            .map_or((rest, None), |(a, b)| (a, Some(b)));
        let transport = match query {
            Some("transport=udp") => Transport::Udp,
            Some("transport=tcp") => Transport::Tcp,
            None if scheme == "turns" => Transport::Tcp,
            None => Transport::Udp,
            _ => return Err("Invalid TURN transport".into()),
        };
        if scheme == "turns" && transport != Transport::Tcp {
            return Err("TLS TURN requires TCP".into());
        }
        let endpoint = Url::parse(&format!("https://{authority}"))?;
        let hostname = endpoint
            .host_str()
            .ok_or("Invalid TURN hostname")?
            .trim_matches(['[', ']']);
        let port = endpoint
            .port()
            .unwrap_or(if scheme == "turns" { 5349 } else { 3478 });
        if port == 0 {
            return Err("Invalid TURN port".into());
        }
        for ip in pin(host, hostname, port, transport)? {
            pins.entry(hostname.into()).or_default().insert(ip);
            endpoints.insert(TurnEndpoint {
                address: ip,
                port,
                transport,
            });
        }
    }
    for (hostname, addresses) in pins {
        replace_pins(hosts, &hostname, &addresses.into_iter().collect::<Vec<_>>())
    }
    Ok((urls, endpoints.into_iter().collect()))
}
pub fn media_sandbox(networks: &[String], endpoints: &[TurnEndpoint]) -> Result<String> {
    let lans = home_networks(networks)?;
    let mut allowed = lans.iter().map(ToString::to_string).collect::<Vec<_>>();
    if lans.iter().any(|net| matches!(net, IpNet::V4(_))) {
        allowed.push("224.0.0.251/32".into())
    }
    if lans.iter().any(|net| matches!(net, IpNet::V6(_))) {
        allowed.push("ff02::fb/128".into())
    }
    for endpoint in endpoints {
        if !public_address(endpoint.address) {
            return Err("Public media address required".into());
        }
        allowed.push(endpoint.address.to_string())
    }
    Ok(format!("[Service]\nIPAddressAllow={}\n", allowed.join(" ")))
}
/// The capture service's drop-in that lets it open exactly this camera.
pub fn camera_sandbox(device: &str) -> String {
    format!("[Service]\nSupplementaryGroups=video\nDeviceAllow={device} rw\n")
}
pub fn camera_configuration<R: ConfigurationRepository>(
    repository: &R,
    root: &Path,
    selected: Option<&str>,
) -> Result<ConfigurationFiles> {
    let path = root.join("capture.json");
    if !repository.exists(&path) {
        if selected.is_some() {
            return Err("Install capture configuration before selecting a camera".into());
        }
        return Ok(BTreeMap::new());
    }
    let mut settings = repository.json(&path)?;
    let device = selected.map(str::to_owned).or_else(|| {
        settings
            .get("camera_device")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    let Some(device) = device else {
        return Ok(BTreeMap::new());
    };
    if !device
        .strip_prefix("/dev/video")
        .is_some_and(|index| !index.is_empty() && index.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err("Select an explicit /dev/videoN camera".into());
    }
    settings["camera_device"] = device.clone().into();
    Ok(BTreeMap::from([
        ("capture.json".into(), serde_json::to_string(&settings)?),
        ("camera-sandbox.conf".into(), camera_sandbox(&device)),
    ]))
}
pub fn configuration<R: ConfigurationRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    options: &UpgradeOptions,
    accounts: &[Account; 3],
    root: &Path,
) -> Result<ConfigurationFiles> {
    let origin = app_origin(&options.app_origin)?;
    let mut environment = repository
        .text(&root.join("hub.env"))?
        .lines()
        .filter(|line| {
            !line.starts_with("FAMBUDDY_APP_ORIGINS=") && !line.starts_with("FAMBUDDY_WEB_DIR=")
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    environment.push(format!("FAMBUDDY_APP_ORIGINS={origin}"));
    let mut hosts = repository.text(&root.join("provider-hosts"))?;
    remove_vulture_origin(&mut environment, &mut hosts);
    pin_providers(host, &mut hosts);
    let mut agent = repository.json(&root.join("agent.json"))?;
    let object = agent.as_object_mut().ok_or("Invalid agent configuration")?;
    object.entry("voice_feedback").or_insert(true.into());
    object.entry("display_enabled").or_insert(false.into());
    if let Some(settings) = &options.hardware {
        crate::domain::hardware::apply_agent(object, settings);
    }
    let native: crate::domain::configuration::Configuration =
        serde_json::from_value(agent.clone())?;
    native.validate()?;
    agent
        .as_object_mut()
        .ok_or("Invalid agent configuration")?
        .entry("webrtc")
        .or_insert(true.into());
    agent["voice_model"] = "/opt/fambuddy/models/en_US-ljspeech-medium.onnx".into();
    if let Some(value) = &options.media.relay_origin {
        configure_origin(
            host,
            &mut environment,
            &mut hosts,
            value,
            "FAMBUDDY_RELAY_ORIGIN",
        )?
    }
    let existing = agent
        .get("turn_urls")
        .map(|v| serde_json::from_value::<Vec<String>>(v.clone()))
        .transpose()?
        .unwrap_or_default();
    let urls = options.media.turn_urls.as_ref().unwrap_or(&existing);
    let mut endpoints = vec![];
    if !urls.is_empty() {
        let (configured, pinned) = configure_turn(host, urls, &mut hosts)?;
        environment.retain(|line| !line.starts_with("FAMBUDDY_TURN_URLS="));
        environment.push(format!("FAMBUDDY_TURN_URLS={}", configured.join(",")));
        agent["turn_urls"] = serde_json::to_value(configured)?;
        endpoints = pinned;
    }
    let mut addresses = BTreeSet::new();
    for line in hosts.lines() {
        let fields = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>();
        if fields.len() >= 2 {
            let ip = fields[0].parse::<IpAddr>()?;
            if public_address(ip) {
                addresses.insert(ip);
            }
        }
    }
    let mut files = BTreeMap::from([
        ("hub.env".into(), environment.join("\n") + "\n"),
        ("provider-hosts".into(), hosts),
        ("agent.json".into(), serde_json::to_string(&agent)?),
        (
            "firewall.nft".into(),
            super::firewall::rules(
                accounts,
                &options.networks,
                &addresses.into_iter().collect::<Vec<_>>(),
                &endpoints,
            )?,
        ),
        (
            "media-sandbox.conf".into(),
            media_sandbox(&options.networks, &endpoints)?,
        ),
    ]);
    files.extend(capture_configuration(repository, options, root)?);
    Ok(files)
}
pub fn local_ipv4(address: &str, lan: &str) -> Result<Ipv4Addr> {
    let address = address.parse::<Ipv4Addr>()?;
    let networks = home_networks(&[lan.into()])?;
    if !networks[0].contains(&IpAddr::V4(address)) {
        return Err("IPv4 address must belong to the selected home network".into());
    }
    Ok(address)
}
/// The capture settings and camera drop-in. `--redetect` replaces an existing capture
/// configuration's microphone and camera with the detected ones; otherwise they are
/// kept. A missing capture configuration is never created here.
fn capture_configuration<R: ConfigurationRepository>(
    repository: &R,
    options: &UpgradeOptions,
    root: &Path,
) -> Result<ConfigurationFiles> {
    let redetected = options
        .hardware
        .as_ref()
        .filter(|settings| settings.replace && repository.exists(&root.join("capture.json")));
    let selected = options
        .media
        .camera_device
        .clone()
        .or_else(|| redetected.and_then(|settings| settings.camera.clone()));
    let mut files = camera_configuration(repository, root, selected.as_deref())?;
    if let Some(settings) = redetected {
        let mut capture = match files.get("capture.json") {
            Some(body) => serde_json::from_str(body)?,
            None => repository.json(&root.join("capture.json"))?,
        };
        crate::domain::hardware::apply_capture(
            capture
                .as_object_mut()
                .ok_or("Invalid capture configuration")?,
            settings,
        );
        if let Some(device) = &options.media.camera_device {
            capture["camera_device"] = device.clone().into();
        }
        files.insert("capture.json".into(), serde_json::to_string(&capture)?);
    }
    Ok(files)
}
