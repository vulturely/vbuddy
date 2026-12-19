//! Reversible application/configuration migration, preserving keys and identity.
use super::{configuration, models, verification};
use crate::{
    application::ports::deployment::{
        ConfigurationRepository, DeploymentHost, DeploymentRepository,
    },
    domain::{deployment::*, local_ai},
    Result,
};
use std::path::Path;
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
/// Moves `settings[key]` to a name that survives card renumbering; says what changed.
fn stable_device(
    settings: &mut serde_json::Value,
    key: &str,
    cards: &[crate::domain::hardware::SoundCard],
    detected: Option<&str>,
) -> Option<String> {
    let kept = settings.get(key)?.as_str()?.to_owned();
    let stable = crate::domain::hardware::stable_alsa(&kept, cards)
        .or_else(|| detected.map(str::to_owned))?;
    if stable == kept {
        return None;
    }
    settings[key] = stable.clone().into();
    Some(format!("{key} {kept} is now {stable}"))
}
fn services<H: DeploymentHost>(host: &H, action: &str, names: &[&str]) -> Result<()> {
    let mut command = CommandSpec::new("systemctl").arg(action);
    for name in names {
        command = command.arg(*name)
    }
    host.run(&command)?;
    Ok(())
}
/// Capture and its light, in start order: the indicator starts before capture, which
/// needs it.
pub const LISTENING: [&str; 2] = ["fambuddy-indicator.service", "fambuddy-capture.service"];
/// Who made sure nothing can listen while services are replaced.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listening {
    /// The reviewed administrator upgrade: a parent muted Buddy.
    MutedByParent,
    /// The signed-release updater or the administrator's installer stopped capture and
    /// the indicator itself, so no microphone or camera is open; a parent's mute is not
    /// required.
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
/// Turns on the microphone service and its light (`--enable-listening`): installs this
/// release's units where missing, then enables both at boot and starts the indicator
/// before capture, which needs it. Capture still listens only while a parent has
/// listening on.
pub fn enable_listening<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    repo: &Path,
) -> Result<()> {
    let paths = repository.paths();
    if !ConfigurationRepository::exists(repository, &paths.root.join("capture.json")) {
        return Err(
            "No microphone is set up for FamBuddy; connect one and run the installer with --redetect"
                .into(),
        );
    }
    let sources = OPTIONAL
        .iter()
        .map(|(name, source)| ((*name).to_owned(), (*source).to_owned()))
        .collect::<Vec<_>>();
    repository.install_units(repo, &sources)?;
    services(host, "daemon-reload", &[])?;
    services(host, "enable", &LISTENING)?;
    for service in LISTENING {
        services(host, "start", &[service])?;
    }
    Ok(())
}
/// Turns the microphone service and its light off now and at boot
/// (`--disable-listening`); capture stops first.
pub fn disable_listening<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
) -> Result<()> {
    let installed = LISTENING
        .iter()
        .rev()
        .copied()
        .filter(|service| {
            ConfigurationRepository::exists(repository, &repository.paths().units.join(service))
        })
        .collect::<Vec<_>>();
    if installed.is_empty() {
        return Ok(());
    }
    let mut command = CommandSpec::new("systemctl").arg("disable").arg("--now");
    for service in installed {
        command = command.arg(service);
    }
    host.run(&command)?;
    Ok(())
}
/// The administrator's upgrade (`fambuddy-pi.sh`). Like the updater, it stops capture
/// and the indicator where they run instead of needing a parent's mute, upgrades, then
/// starts them again on the new release or the rolled-back one.
pub fn upgrade_stopping_capture<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    options: &UpgradeOptions,
) -> Result<UpgradeOutcome> {
    let mut running = vec![];
    for service in LISTENING {
        if active(host, service)? {
            running.push(service);
        }
    }
    // Nothing may listen while services are replaced: capture first, then its light.
    let stopping = running.iter().rev().copied().collect::<Vec<_>>();
    let stopped = if stopping.is_empty() {
        Ok(())
    } else {
        services(host, "stop", &stopping)
    };
    let result = stopped.and_then(|_| run(repository, host, options, Listening::StoppedForUpdate));
    let mut restored = Ok(());
    for service in running {
        if let Err(error) = services(host, "start", &[service]) {
            restored = Err(error);
        }
    }
    let outcome = result?;
    restored?;
    Ok(outcome)
}
/// The agent's speaker and capture's microphone drop-ins. A device kept by card number
/// points at another card once cards are renumbered (a USB device plugged in later, a
/// removed HAT): it is named by its card, or the detected device is taken when the
/// number no longer lists it. Adds the drop-ins; returns what moved, for the
/// administrator.
fn sound<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    files: &mut ConfigurationFiles,
    hardware: Option<&crate::domain::hardware::HardwareSettings>,
    dropins: &mut Vec<(std::path::PathBuf, String)>,
) -> Result<Vec<String>> {
    let paths = repository.paths();
    let mut agent: serde_json::Value = serde_json::from_str(&files["agent.json"])?;
    let mut capture = match files.get("capture.json") {
        Some(body) => Some(serde_json::from_str::<serde_json::Value>(body)?),
        None if ConfigurationRepository::exists(repository, &paths.root.join("capture.json")) => {
            Some(repository.json(&paths.root.join("capture.json"))?)
        }
        None => None,
    };
    let mut devices = vec![];
    if let Some(moved) = stable_device(
        &mut agent,
        "speaker",
        &super::hardware::listed_cards(host, crate::domain::hardware::Direction::Playback),
        hardware.map(|settings| settings.speaker.as_str()),
    ) {
        devices.push(moved);
        files.insert("agent.json".into(), serde_json::to_string(&agent)?);
    }
    if let Some(capture) = capture.as_mut() {
        if let Some(moved) = stable_device(
            capture,
            "microphone",
            &super::hardware::listed_cards(host, crate::domain::hardware::Direction::Capture),
            hardware.map(|settings| settings.microphone.as_str()),
        ) {
            devices.push(moved);
            files.insert("capture.json".into(), serde_json::to_string(capture)?);
        }
    }
    dropins.extend(super::hardware::audio_dropins(
        host,
        &paths.units,
        agent["speaker"].as_str().unwrap_or("default"),
        capture
            .as_ref()
            .map(|capture| capture["microphone"].as_str().unwrap_or("default")),
    ));
    Ok(devices)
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
    // The installed role is kept: a Sibling stays a Sibling, with no agent, capture,
    // screen, sound, camera or updater units.
    let role =
        super::sibling::installed(repository, &repository.paths().root)?.keep(options.role)?;
    let buddy = role == Role::Buddy;
    let core = role.services();
    configuration::home_networks(&options.networks)?;
    for (service, _) in OPTIONAL {
        if active(host, service)? {
            return Err("Stop capture and indicator before upgrading".into());
        }
    }
    repository.require_existing(&options.hub_binary, &options.device_binary)?;
    let paths = repository.paths();
    // A Sibling has no microphone or camera to mute.
    if buddy && listening == Listening::MutedByParent {
        verification::require_muted(host, &options.device_binary, &paths.root.join("agent.json"))?;
    }
    models::validate_voice(repository, &options.models)?;
    let accounts = [
        host.account("fambuddy-hub")?,
        host.account("fambuddy-agent")?,
        host.account("fambuddy-capture")?,
    ];
    let mut files =
        configuration::configuration(repository, host, options, &accounts, &paths.root)?;
    let unpinned =
        configuration::unpinned_providers(files.get("provider-hosts").map_or("", String::as_str));
    if buddy
        && serde_json::from_str::<serde_json::Value>(&files["agent.json"])?["display_enabled"]
            .as_bool()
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
    let mut sources = core
        .iter()
        .map(|service| {
            (
                service.to_string(),
                format!("devices/fambuddy/linux/systemd/{service}"),
            )
        })
        .collect::<Vec<_>>();
    for (service, source) in OPTIONAL.iter().filter(|_| buddy) {
        if ConfigurationRepository::exists(repository, &paths.units.join(service)) {
            sources.push(((*service).into(), (*source).into()))
        }
    }
    for unit in UPDATER.iter().filter(|_| buddy) {
        let source = format!("devices/fambuddy/linux/systemd/{unit}");
        if ConfigurationRepository::exists(repository, &options.repo.join(&source)) {
            sources.push(((*unit).into(), source))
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
    let mut dropins = vec![];
    if buddy {
        dropins.push((
            paths.units.join("fambuddy-agent.service.d/media.conf"),
            files["media-sandbox.conf"].clone(),
        ));
    }
    if let Some(server) = ai {
        dropins.extend(super::local_ai::dropins(paths, server));
    }
    if let Some(body) = files.get("camera-sandbox.conf").filter(|_| buddy) {
        dropins.push((
            paths.units.join("fambuddy-capture.service.d/camera.conf"),
            body.clone(),
        ))
    }
    // Sound devices follow the configured speaker and microphone (the unit files allow
    // none themselves). A Sibling has none.
    let devices = if buddy {
        sound(
            repository,
            host,
            &mut files,
            options.hardware.as_ref(),
            &mut dropins,
        )?
    } else {
        vec![]
    };
    let mut changed = sources
        .iter()
        .map(|(name, _)| paths.units.join(name))
        .collect::<Vec<_>>();
    changed.extend(dropins.iter().map(|(path, _)| path.clone()));
    let saved = repository.save_units(&backup, &changed)?;
    for service in core {
        if !active(host, service)? {
            return Err("Start the existing hub and agent before verified upgrade".into());
        }
    }
    services(host, "stop", core)?;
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
        // Installed devices converge too: pinning mDNS only on a fresh install
        // would leave every existing device publishing an AAAA record the
        // IPv4-only gateway cannot serve, and failing verification below.
        super::avahi::configure(repository, host)?;
        services(host, "daemon-reload", &[])?;
        services(host, "start", core)?;
        services(host, "is-active", core)?;
        let binary = verification::verify_services(repository, host)?;
        let agent = paths.root.join("agent.json");
        match listening {
            // A Sibling has no agent: the hub's TLS, origin and isolation are checked.
            _ if !buddy => {}
            Listening::MutedByParent => verification::require_muted(host, &binary, &agent)?,
            Listening::StoppedForUpdate => {
                verification::require_authenticated(host, &binary, &agent)?
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let stopped = services(host, "stop", core);
        let restored = repository.rollback(&backup, swapped, &files, &saved);
        let rules = host.run(
            &CommandSpec::new("nft")
                .arg("-f")
                .arg(paths.root.join("firewall.nft").to_string_lossy()),
        );
        let reload = services(host, "daemon-reload", &[]);
        let restarted = services(host, "start", core);
        stopped?;
        restored?;
        rules?;
        reload?;
        restarted?;
        return Err(error);
    }
    // Installations made before boot start was enabled come back after a reboot too.
    services(host, "enable", role.boot())?;
    // Settings chosen from the hardware start or stop the service afterwards
    // (`auto::run`); otherwise an installed one restarts on the new server build.
    if ai.is_none() && ai_installed {
        super::local_ai::restart(host)?;
    }
    let after = match listening {
        _ if !buddy => "a Sibling has no microphone, speaker, camera or screen",
        Listening::MutedByParent => "capture and camera remain off",
        Listening::StoppedForUpdate => "capture and the indicator start again as they were",
    };
    Ok(UpgradeOutcome {
        devices,
        backup,
        message: format!(
            "Upgraded native services. Database and identity preserved; {after}.{unpinned}"
        ),
    })
}
