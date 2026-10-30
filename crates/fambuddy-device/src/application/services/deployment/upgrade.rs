//! Reversible application/configuration migration, preserving keys and identity.
use super::{configuration, models, verification};
use crate::{
    application::ports::deployment::{
        ConfigurationRepository, DeploymentHost, DeploymentRepository,
    },
    domain::{deployment::*, local_ai},
    Result,
};
const SERVICES: [&str; 2] = ["fambuddy-agent.service", "fambuddy-hub.service"];
/// The signed-release updater's own units, installed whenever a release carries them.
pub const UPDATER: [&str; 3] = [
    "fambuddy-updater.service",
    "fambuddy-updater.timer",
    "fambuddy-updater.path",
];
const OPTIONAL: [(&str, &str); 2] = [
    (
        "fambuddy-capture.service",
        "devices/fambuddy/linux/systemd/fambuddy-capture.service",
    ),
    (
        "fambuddy-indicator.service",
        "devices/fambuddy/raspberry-pi/fambuddy-indicator.service",
    ),
];
fn active<H: DeploymentHost>(host: &H, service: &str) -> Result<bool> {
    Ok(host
        .run(
            &CommandSpec::new("systemctl")
                .arg("is-active")
                .arg("--quiet")
                .arg(service)
                .unchecked()
                .with_timeout(10),
        )?
        .success)
}
fn services<H: DeploymentHost>(host: &H, action: &str, names: &[&str]) -> Result<()> {
    let mut command = CommandSpec::new("systemctl").arg(action);
    for name in names {
        command = command.arg(*name)
    }
    host.run(&command)?;
    Ok(())
}
/// Who made sure nothing can listen while services are replaced.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listening {
    /// The reviewed administrator upgrade: a parent muted Buddy.
    MutedByParent,
    /// The signed-release updater stopped capture and the indicator itself, so no
    /// microphone or camera is open; a parent's mute is not required.
    StoppedForUpdate,
}
pub fn upgrade<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    options: &UpgradeOptions,
) -> Result<UpgradeOutcome> {
    run(repository, host, options, Listening::MutedByParent)
}
/// The same reviewed upgrade for a release the updater already verified against the
/// release key. Only the listening precondition differs: capture and the indicator must
/// already be stopped (still enforced below), and afterwards the agent must authenticate
/// to the hub instead of reading as muted. The caller restarts what it stopped.
pub fn upgrade_release<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    options: &UpgradeOptions,
) -> Result<UpgradeOutcome> {
    run(repository, host, options, Listening::StoppedForUpdate)
}
fn run<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    options: &UpgradeOptions,
    listening: Listening,
) -> Result<UpgradeOutcome> {
    if host.effective_uid() != 0 {
        return Err("Run the reviewed upgrade as administrator".into());
    }
    let resolved = super::network::upgrade(repository, options)?;
    let options = &resolved;
    configuration::home_networks(&options.networks)?;
    for (service, _) in OPTIONAL {
        if active(host, service)? {
            return Err("Stop capture and indicator before upgrading".into());
        }
    }
    repository.require_existing(&options.hub_binary, &options.device_binary)?;
    let paths = repository.paths();
    if listening == Listening::MutedByParent {
        verification::require_muted(host, &options.device_binary, &paths.root.join("agent.json"))?;
    }
    models::validate_voice(repository, &options.models)?;
    let accounts = [
        host.account("fambuddy-hub")?,
        host.account("fambuddy-agent")?,
        host.account("fambuddy-capture")?,
    ];
    let files = configuration::configuration(repository, host, options, &accounts, &paths.root)?;
    let unpinned =
        configuration::unpinned_providers(files.get("provider-hosts").map_or("", String::as_str));
    if serde_json::from_str::<serde_json::Value>(&files["agent.json"])?["display_enabled"].as_bool()
        == Some(true)
        && !repository.display_bundle_available(&options.repo)
    {
        return Err("Build the enabled display before upgrading".into());
    }
    if files.contains_key("camera-sandbox.conf") && !host.available("ffmpeg") {
        return Err("Install the reviewed camera prerequisite before camera setup".into());
    }
    let backup = repository.create_backup(&uuid::Uuid::new_v4().simple().to_string())?;
    let staged = paths
        .application
        .with_file_name(format!("fambuddy-stage-{}", uuid::Uuid::new_v4().simple()));
    repository.stage_application(&StageApplication {
        destination: staged.clone(),
        repo: options.repo.clone(),
        hub_binary: options.hub_binary.clone(),
        device_binary: options.device_binary.clone(),
        models: options.models.clone(),
        previous: Some(paths.application.clone()),
        owner: host.account("root")?,
    })?;
    let staged_rules = backup.join("firewall.new.nft");
    repository.private_file(&PrivateFile {
        path: staged_rules.clone(),
        body: files["firewall.nft"].as_bytes().to_vec(),
        owner: host.account("root")?,
        mode: 0o600,
    })?;
    host.run(
        &CommandSpec::new("nft")
            .arg("--check")
            .arg("-f")
            .arg(staged_rules.to_string_lossy()),
    )?;
    repository.backup_configuration(&backup)?;
    let mut sources = SERVICES
        .iter()
        .map(|service| {
            (
                service.to_string(),
                format!("devices/fambuddy/linux/systemd/{service}"),
            )
        })
        .collect::<Vec<_>>();
    for (service, source) in OPTIONAL {
        if ConfigurationRepository::exists(repository, &paths.units.join(service)) {
            sources.push((service.into(), source.into()))
        }
    }
    for unit in UPDATER {
        let source = format!("devices/fambuddy/linux/systemd/{unit}");
        if ConfigurationRepository::exists(repository, &options.repo.join(&source)) {
            sources.push((unit.into(), source))
        }
    }
    // On-device AI: as the hardware settings choose (install-system --auto), otherwise an
    // installed service keeps its settings and gets this release's unit.
    let ai = options.hardware.as_ref().map(|settings| settings.ai);
    let ai_installed =
        ConfigurationRepository::exists(repository, &paths.units.join(local_ai::UNIT));
    if ai.flatten().is_some()
        || (ai_installed
            && ConfigurationRepository::exists(
                repository,
                &options.repo.join(local_ai::UNIT_SOURCE),
            ))
    {
        sources.push((local_ai::UNIT.into(), local_ai::UNIT_SOURCE.into()));
    }
    let mut dropins = vec![(
        paths.units.join("fambuddy-agent.service.d/media.conf"),
        files["media-sandbox.conf"].clone(),
    )];
    if let Some(server) = ai {
        dropins.extend(super::local_ai::dropins(paths, server));
    }
    if let Some(body) = files.get("camera-sandbox.conf") {
        dropins.push((
            paths.units.join("fambuddy-capture.service.d/camera.conf"),
            body.clone(),
        ))
    }
    // Sound devices follow the configured speaker and microphone (the unit files allow
    // none themselves).
    let agent: serde_json::Value = serde_json::from_str(&files["agent.json"])?;
    let capture = match files.get("capture.json") {
        Some(body) => Some(serde_json::from_str::<serde_json::Value>(body)?),
        None if ConfigurationRepository::exists(repository, &paths.root.join("capture.json")) => {
            Some(repository.json(&paths.root.join("capture.json"))?)
        }
        None => None,
    };
    dropins.extend(super::hardware::audio_dropins(
        host,
        &paths.units,
        agent["speaker"].as_str().unwrap_or("default"),
        capture
            .as_ref()
            .map(|capture| capture["microphone"].as_str().unwrap_or("default")),
    ));
    let mut changed = sources
        .iter()
        .map(|(name, _)| paths.units.join(name))
        .collect::<Vec<_>>();
    changed.extend(dropins.iter().map(|(path, _)| path.clone()));
    let saved = repository.save_units(&backup, &changed)?;
    for service in SERVICES {
        if !active(host, service)? {
            return Err("Start the existing hub and agent before verified upgrade".into());
        }
    }
    services(host, "stop", &SERVICES)?;
    let mut swapped = false;
    let result: Result<()> = (|| {
        repository.swap_application(&backup, &staged)?;
        swapped = true;
        repository.apply_configuration(&files)?;
        repository.install_units(&options.repo, &sources)?;
        repository.install_dropins(&dropins)?;
        host.run(
            &CommandSpec::new("nft")
                .arg("-f")
                .arg(paths.root.join("firewall.nft").to_string_lossy()),
        )?;
        services(host, "daemon-reload", &[])?;
        services(host, "start", &SERVICES)?;
        services(host, "is-active", &SERVICES)?;
        let binary = verification::verify_services(repository, host)?;
        let agent = paths.root.join("agent.json");
        match listening {
            Listening::MutedByParent => verification::require_muted(host, &binary, &agent)?,
            Listening::StoppedForUpdate => {
                verification::require_authenticated(host, &binary, &agent)?
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let stopped = services(host, "stop", &SERVICES);
        let restored = repository.rollback(&backup, swapped, &files, &saved);
        let rules = host.run(
            &CommandSpec::new("nft")
                .arg("-f")
                .arg(paths.root.join("firewall.nft").to_string_lossy()),
        );
        let reload = services(host, "daemon-reload", &[]);
        let restarted = services(host, "start", &SERVICES);
        stopped?;
        restored?;
        rules?;
        reload?;
        restarted?;
        return Err(error);
    }
    // Settings chosen from the hardware start or stop the service afterwards
    // (`auto::run`); otherwise an installed one restarts on the new server build.
    if ai.is_none() && ai_installed {
        super::local_ai::restart(host)?;
    }
    let after = match listening {
        Listening::MutedByParent => "capture and camera remain off",
        Listening::StoppedForUpdate => "the updater restarts what it stopped",
    };
    Ok(UpgradeOutcome {
        backup,
        message: format!(
            "Upgraded native services. Database and identity preserved; {after}.{unpinned}"
        ),
    })
}
