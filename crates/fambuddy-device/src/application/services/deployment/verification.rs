//! Read-only service isolation, native gRPC mute, and configured TLS/CORS checks.
use crate::{
    application::ports::deployment::{
        ConfigurationRepository, DeploymentHost, DeploymentRepository,
    },
    domain::deployment::CommandSpec,
    Result,
};
use std::path::Path;
/// The device settings the agent's credential authenticates for, read as the agent.
fn gateway_settings<H: DeploymentHost>(
    host: &H,
    binary: &Path,
    configuration: &Path,
) -> Result<Vec<serde_json::Value>> {
    let output = host.run(
        &CommandSpec::new("runuser")
            .arg("-u")
            .arg("fambuddy-agent")
            .arg("--")
            .arg(binary.to_string_lossy())
            .arg("gateway-status")
            .arg("--config")
            .arg(configuration.to_string_lossy())
            .with_timeout(10),
    )?;
    match serde_json::from_slice(&output.stdout)? {
        serde_json::Value::Array(items) if !items.is_empty() => Ok(items),
        _ => Err("The agent could not authenticate to the hub".into()),
    }
}
pub fn require_muted<H: DeploymentHost>(
    host: &H,
    binary: &Path,
    configuration: &Path,
) -> Result<()> {
    let settings = gateway_settings(host, binary, configuration)
        .map_err(|_| "Mute Buddy from the existing parent controls before upgrading")?;
    if !settings
        .iter()
        .all(|item| item.get("muted").and_then(serde_json::Value::as_bool) == Some(true))
    {
        return Err("Mute Buddy from the existing parent controls before upgrading".into());
    }
    Ok(())
}
/// The installed agent authenticates to the installed hub, muted or not.
pub fn require_authenticated<H: DeploymentHost>(
    host: &H,
    binary: &Path,
    configuration: &Path,
) -> Result<()> {
    gateway_settings(host, binary, configuration).map(|_| ())
}
fn connection<H: DeploymentHost>(
    host: &H,
    binary: &Path,
    account: &str,
    address: &str,
    expected: bool,
) -> Result<()> {
    let output = host.run(
        &CommandSpec::new("runuser")
            .arg("-u")
            .arg(account)
            .arg("--")
            .arg(binary.to_string_lossy())
            .arg("tcp-probe")
            .arg("--address")
            .arg(address)
            .arg("--port")
            .arg(if address == "1.1.1.1" { "80" } else { "5443" })
            .unchecked()
            .with_timeout(5),
    )?;
    if output.success != expected {
        return Err(format!("Unexpected TCP access for {account} to {address}").into());
    }
    Ok(())
}
pub fn verify_installation<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
) -> Result<String> {
    let binary = verify_services(repository, host)?;
    // A Sibling has no agent, microphone or camera to mute.
    if super::sibling::installed(repository, &repository.paths().root)?
        == crate::domain::deployment::Role::Sibling
    {
        return Ok("Verified TLS, configured app CORS and the Sibling's service isolation".into());
    }
    require_muted(host, &binary, &repository.paths().root.join("agent.json"))?;
    Ok(
        "Verified TLS, configured app CORS, authenticated native gRPC and muted device settings"
            .into(),
    )
}
/// Fails when the installed Avahi configuration would publish an AAAA record that the
/// IPv4-only gateway cannot serve. A package upgrade can restore the distribution's
/// defaults, which puts every parent app back behind an unreachable address.
pub fn require_ipv4_mdns<R: DeploymentRepository>(repository: &R) -> Result<()> {
    let path = repository.paths().system.join(super::avahi::CONFIG);
    // Nothing installed to publish mDNS: `avahi::configure` writes it when it lands.
    if !ConfigurationRepository::exists(repository, &path) {
        return Ok(());
    }
    if !super::avahi::is_ipv4_only(&repository.text(&path)?) {
        return Err(
            "mDNS would publish IPv6 that the IPv4-only gateway cannot serve; re-run provisioning"
                .into(),
        );
    }
    // `avahi::configure` writes the service file beside the configuration on both the
    // fresh and the upgrade path, so its absence here means a package removed what a
    // parent's app looks for.
    let service = repository.paths().system.join(super::avahi::SERVICE);
    if !ConfigurationRepository::exists(repository, &service)
        || repository.text(&service)? != super::avahi::SERVICE_FILE
    {
        return Err("mDNS no longer advertises the gateway; re-run provisioning".into());
    }
    Ok(())
}
/// Network isolation, TLS and app CORS of the installed services; returns the installed
/// device binary for the gateway check that follows.
pub fn verify_services<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
) -> Result<std::path::PathBuf> {
    if host.effective_uid() != 0 {
        return Err("Run verification with administrator privileges".into());
    }
    let binary = repository.paths().application.join("bin/fambuddy-device");
    for account in ["fambuddy-agent", "fambuddy-capture", "fambuddy-hub"] {
        connection(host, &binary, account, "1.1.1.1", false)?;
    }
    connection(host, &binary, "fambuddy-agent", "127.0.0.1", true)?;
    connection(host, &binary, "fambuddy-capture", "127.0.0.1", false)?;
    connection(host, &binary, "fambuddy-hub", "127.0.0.1", false)?;
    require_ipv4_mdns(repository)?;
    let root = &repository.paths().root;
    let environment = repository.text(&root.join("hub.env"))?;
    let origin = environment
        .lines()
        .find_map(|line| line.strip_prefix("FAMBUDDY_APP_ORIGINS="))
        .ok_or("Missing app origin")?
        .trim()
        .trim_matches(['\'', '"']);
    let origin = super::configuration::app_origin(origin)?;
    let response = host.run(
        &CommandSpec::new("curl")
            .arg("--fail")
            .arg("--silent")
            .arg("--show-error")
            .arg("--retry")
            .arg("3")
            .arg("--retry-connrefused")
            .arg("--retry-delay")
            .arg("1")
            .arg("--max-time")
            .arg("5")
            .arg("--cacert")
            .arg(root.join("ca.crt").to_string_lossy())
            .arg("--request")
            .arg("OPTIONS")
            .arg("--dump-header")
            .arg("-")
            .arg("--output")
            .arg("/dev/null")
            .arg("--header")
            .arg(format!("Origin: {origin}"))
            .arg("--header")
            .arg("Access-Control-Request-Method: POST")
            .arg("--header")
            .arg("Access-Control-Request-Headers: content-type,x-grpc-web,authorization")
            .arg("https://127.0.0.1:5443/rpc/vulture.fambuddy.v1.FamBuddyGatewayService/PairPhone"),
    )?;
    let headers = String::from_utf8(response.stdout)?.to_lowercase();
    if !headers.contains(&format!(
        "access-control-allow-origin: {}",
        origin.to_lowercase()
    )) {
        return Err("Configured app origin is not allowed".into());
    }
    Ok(binary)
}

/// The native speech assets every release carries in `target/native`. The phoneme table
/// stands for the phonemizer data: it is a file, so an empty data directory is caught
/// too, and Piper cannot speak without it.
const SPEECH_ASSETS: [&str; 3] = [
    "lib/libpiper.so",
    "lib/libvosk.so",
    "share/espeak-ng-data/phontab",
];
/// Refuse an archive whose native speech bundle is incomplete before anything is
/// downloaded or changed. The installation repository checks the staged tree as well,
/// but only once models are on disk and the device is about to go down.
///
/// A release that carries no `target/native` at all is an older one: an upgrade may
/// keep the installed libraries (docs/platform-build-deploy.md), so only a fresh
/// install insists on them.
pub fn require_speech_bundle<R: ConfigurationRepository>(
    repository: &R,
    repo: &Path,
    fresh: bool,
) -> Result<()> {
    let native = repo.join("target/native");
    let present: Vec<&str> = SPEECH_ASSETS
        .iter()
        .copied()
        .filter(|asset| repository.exists(&native.join(asset)))
        .collect();
    if present.len() == SPEECH_ASSETS.len() || (present.is_empty() && !fresh) {
        return Ok(());
    }
    let missing = SPEECH_ASSETS
        .iter()
        .filter(|asset| !present.contains(*asset))
        .map(|asset| format!("target/native/{asset}"))
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "This release is missing part of its native speech bundle ({missing}). Download the release again, or build the bundle with scripts/build/build-native-sdk.sh."
    )
    .into())
}

/// LED policy is platform-independent; a missing/stale status always means off.
pub fn indicator_pattern(
    record: Option<(&str, std::time::SystemTime)>,
    now: std::time::SystemTime,
) -> (bool, bool) {
    let Some((state, updated)) = record else {
        return (false, false);
    };
    if now.duration_since(updated).unwrap_or_default() >= std::time::Duration::from_secs(4) {
        return (false, false);
    }
    (
        matches!(
            state,
            "local-listening" | "live-talk" | "live-view" | "reading" | "speaking"
        ),
        // Blinks while the camera or a live talk is in use, a photo for reading included.
        matches!(state, "live-talk" | "live-view" | "reading"),
    )
}
