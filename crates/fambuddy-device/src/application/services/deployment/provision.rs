//! Fresh, explicitly muted Linux installation; capture is never started here.
use super::{
    configuration::{self, configure_origin, configure_turn, media_sandbox},
    firewall, identity, models, sibling,
};
use crate::{
    application::ports::deployment::{
        ConfigurationRepository, DeploymentHost, DeploymentRepository,
    },
    domain::deployment::*,
    Result,
};

pub fn provision<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    options: &ProvisionOptions,
) -> Result<String> {
    let resolved = super::network::provision(host, options)?;
    let options = &resolved;
    configuration::app_origin(&options.app_origin)?;
    if let Some(origin) = &options.media.relay_origin {
        configuration::relay_origin(origin)?;
    }
    models::validate_voice(repository, &repository.paths().application.join("models"))?;
    let address = configuration::local_ipv4(&options.address, &options.lan)?;
    if !options.hostname.ends_with(".local")
        || !options
            .hostname
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
    {
        return Err("A local hostname is required".into());
    }
    if host.effective_uid() != 0 {
        return Err("Run the reviewed installer as root".into());
    }
    repository.require_fresh()?;
    let accounts = [
        host.account("fambuddy-hub")?,
        host.account("fambuddy-agent")?,
        host.account("fambuddy-capture")?,
    ];
    let root_account = host.account("root")?;
    // Fixed family-AI vendor endpoints the hub may reach after parent approval.
    let mut hosts = "127.0.0.1 localhost\n::1 localhost\n".to_owned();
    configuration::pin_providers(host, &mut hosts);
    let unpinned = configuration::unpinned_providers(&hosts);
    let mut environment = vec![];
    if let Some(origin) = &options.media.relay_origin {
        configure_origin(
            host,
            &mut environment,
            &mut hosts,
            origin,
            "FAMBUDDY_RELAY_ORIGIN",
        )?
    }
    let mut endpoints = vec![];
    let mut normalized = options.clone();
    if let Some(urls) = options
        .media
        .turn_urls
        .as_ref()
        .filter(|urls| !urls.is_empty())
    {
        let (values, pins) = configure_turn(host, urls, &mut hosts)?;
        normalized.media.turn_urls = Some(values);
        endpoints = pins;
    }
    let outbound = hosts
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::parse::<std::net::IpAddr>)
        .collect::<std::result::Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|ip| !ip.is_loopback())
        .collect::<Vec<_>>();
    let boundary = firewall::rules(
        &accounts,
        std::slice::from_ref(&options.lan),
        &outbound,
        &endpoints,
    )?;
    let root = &repository.paths().root;
    repository.private_file(&PrivateFile {
        path: root.join("firewall.nft"),
        body: boundary.into_bytes(),
        owner: root_account,
        mode: 0o600,
    })?;
    host.run(
        &CommandSpec::new("nft")
            .arg("--check")
            .arg("-f")
            .arg(root.join("firewall.nft").to_string_lossy()),
    )?;
    repository.private_file(&PrivateFile {
        path: root.join("provider-hosts"),
        body: hosts.into_bytes(),
        owner: root_account,
        mode: 0o644,
    })?;
    repository.private_file(&PrivateFile {
        path: root.join("media-sandbox.conf"),
        body: media_sandbox(std::slice::from_ref(&options.lan), &endpoints)?.into_bytes(),
        owner: root_account,
        mode: 0o600,
    })?;
    identity::tls(repository, host, &options.hostname, &address.to_string())?;
    identity::initialize(repository, host, &normalized, &accounts)?;
    Ok(format!(
        "Initialized encrypted gateway, muted. Capture services have not been started.{unpinned}"
    ))
}

/// Install native release artifacts into an empty bootstrap application, then provision.
/// A Sibling (`--role sibling`) gets only the firewall, the hub and the on-device AI.
pub fn install_system<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    repo: &std::path::Path,
    options: &ProvisionOptions,
) -> Result<String> {
    if host.effective_uid() != 0 {
        return Err("Run the reviewed installer as root".into());
    }
    repository.require_fresh()?;
    let resolved = super::network::provision(host, options)?;
    let options = &resolved;
    configuration::app_origin(&options.app_origin)?;
    let models = repo.join("models/voice");
    models::validate_voice(repository, &models)?;
    let detected = options.hardware.as_ref().and_then(|s| s.ai);
    // A Sibling exists for its on-device AI: refused before anything is installed.
    let sibling = match (options.role.unwrap_or_default(), detected) {
        (Role::Buddy, _) => None,
        (Role::Sibling, Some(server)) => Some(server),
        (Role::Sibling, None) if options.hardware.is_some() => {
            return Err(sibling::unavailable(sibling::NO_SERVER))
        }
        (Role::Sibling, None) => Some(sibling::prepare_ai(repository, host, repo)?),
    };
    let staged = repository.paths().application.with_file_name(format!(
        "fambuddy-install-{}",
        uuid::Uuid::new_v4().simple()
    ));
    repository.stage_application(&StageApplication {
        destination: staged.clone(),
        repo: repo.to_owned(),
        hub_binary: repo.join("target/release/fambuddy-hub"),
        device_binary: repo.join("target/release/fambuddy-device"),
        models,
        previous: None,
        owner: host.account("root")?,
    })?;
    repository.install_application(&staged)?;
    provision(repository, host, options)?;
    // The gateway serves IPv4 only, so mDNS must not advertise an AAAA record a
    // parent app would dial and stall on (see `avahi`).
    super::avahi::configure(repository, host)?;
    let units = &repository.paths().units;
    let provider_hosts = (
        units.join("fambuddy-hub.service.d/provider-hosts.conf"),
        format!(
            "[Service]\nBindReadOnlyPaths={}/provider-hosts:/etc/hosts\n",
            repository.paths().root.display()
        ),
    );
    if let Some(server) = sibling {
        repository.install_units(repo, &sibling::units(server))?;
        let mut dropins = vec![provider_hosts];
        dropins.extend(sibling::dropins(repository.paths(), server));
        repository.install_dropins(&dropins)?;
        host.run(&CommandSpec::new("systemctl").arg("daemon-reload"))?;
        // Enabled, so the Sibling comes back after a reboot or power cut; its on-device
        // AI is what it is for, so it must start too.
        host.run(
            &CommandSpec::new("systemctl")
                .arg("enable")
                .arg("--now")
                .arg("fambuddy-firewall.service")
                .arg("fambuddy-hub.service")
                .arg(crate::domain::local_ai::UNIT)
                .with_timeout(120),
        )?;
        host.run(
            &CommandSpec::new("systemctl")
                .arg("is-active")
                .arg("fambuddy-hub.service"),
        )?;
        return Ok("Sibling running: the hub and on-device AI only. It has no microphone, speaker, camera or screen.".into());
    }
    let sources = [
        "fambuddy-hub.service",
        "fambuddy-agent.service",
        "fambuddy-firewall.service",
    ]
    .into_iter()
    .map(|name| {
        (
            name.into(),
            format!("devices/fambuddy/linux/systemd/{name}"),
        )
    })
    .chain(super::upgrade::UPDATER.into_iter().filter_map(|name| {
        let source = format!("devices/fambuddy/linux/systemd/{name}");
        ConfigurationRepository::exists(repository, &repo.join(&source))
            .then(|| (name.into(), source))
    }))
    .chain(super::local_ai::units(detected))
    .collect::<Vec<_>>();
    repository.install_units(repo, &sources)?;
    let mut dropins = vec![
        provider_hosts,
        (
            units.join("fambuddy-agent.service.d/media.conf"),
            repository.text(&repository.paths().root.join("media-sandbox.conf"))?,
        ),
    ];
    if let Some(device) = options.hardware.as_ref().and_then(|s| s.camera.as_deref()) {
        dropins.push((
            units.join("fambuddy-capture.service.d/camera.conf"),
            configuration::camera_sandbox(device),
        ));
    }
    let hardware = options.hardware.as_ref();
    if let Some(server) = detected {
        dropins.extend(super::local_ai::dropins(repository.paths(), Some(server)));
    }
    dropins.extend(super::hardware::audio_dropins(
        host,
        units,
        hardware.map_or(DEFAULT_SPEAKER, |s| s.speaker.as_str()),
        hardware.map(|s| s.microphone.as_str()),
    ));
    repository.install_dropins(&dropins)?;
    host.run(&CommandSpec::new("systemctl").arg("daemon-reload"))?;
    // Enabled, so the Buddy comes back after a reboot or power cut with the listening
    // setting a parent last chose.
    host.run(
        &CommandSpec::new("systemctl")
            .arg("enable")
            .arg("--now")
            .arg("fambuddy-firewall.service")
            .arg("fambuddy-hub.service")
            .arg("fambuddy-agent.service"),
    )?;
    host.run(
        &CommandSpec::new("systemctl")
            .arg("is-active")
            .arg("fambuddy-hub.service")
            .arg("fambuddy-agent.service"),
    )?;
    Ok("Gateway running muted. Microphone/camera services are not installed or started.".into())
}
