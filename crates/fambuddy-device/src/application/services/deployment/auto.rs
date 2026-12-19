//! `install-system --auto`, the one-command Pi install: install or upgrade, whichever
//! the device needs, with speaker, microphone, camera, screen, Wi-Fi and on-device AI
//! chosen from the detected hardware. Upgrades keep every installed setting unless the
//! administrator asks to `--redetect` (or picks `--screen` / `--no-screen`).
use super::{
    hardware, local_ai, models, provision, reading, screen, sibling, upgrade, verification,
};
use crate::{
    application::ports::deployment::{
        ConfigurationRepository, DeploymentHost, DeploymentRepository, ModelRepository,
    },
    domain::{deployment::*, hardware::*, local_ai::AiServer},
    Result,
};
use serde_json::Value;
use std::io::Write;

/// What the installed agent shows before this run.
struct Installed {
    agent: Value,
    /// The installed capture camera, if any.
    camera: Option<String>,
    /// Buddy or Sibling, from hub.env; an upgrade keeps it.
    role: Role,
}
impl Installed {
    fn screen(&self) -> Option<u32> {
        (self.agent["display_enabled"].as_bool() == Some(true))
            .then(|| self.agent["display_uid"].as_u64())
            .flatten()
            .and_then(|uid| u32::try_from(uid).ok())
    }
}
fn say(progress: &mut dyn Write, line: &str) -> Result<()> {
    writeln!(progress, "{line}")?;
    progress.flush()?;
    Ok(())
}
fn on(value: bool) -> &'static str {
    if value {
        "on"
    } else {
        "off"
    }
}
pub fn run<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    options: &AutoOptions,
    progress: &mut dyn Write,
) -> Result<String> {
    if host.effective_uid() != 0 {
        return Err("Run the installer with sudo".into());
    }
    let paths = repository.paths().clone();
    let installed = if repository.require_fresh().is_err() {
        let capture = paths.root.join("capture.json");
        let camera = if ConfigurationRepository::exists(repository, &capture) {
            repository.json(&capture)?["camera_device"]
                .as_str()
                .map(str::to_owned)
        } else {
            None
        };
        Some(Installed {
            agent: repository.json(&paths.root.join("agent.json"))?,
            camera,
            role: sibling::installed(repository, &paths.root)?,
        })
    } else {
        None
    };
    // The advertised one-command install carries no --app-origin, so a new FamBuddy
    // pairs with Swavan's hosted parent app unless the administrator names another. An
    // upgrade keeps the installed origin: empty here means "whatever is configured".
    let app_origin = if installed.is_some() || !options.provision.app_origin.is_empty() {
        options.provision.app_origin.clone()
    } else {
        DEFAULT_APP_ORIGIN.to_owned()
    };
    // Nothing is downloaded or installed yet: refuse an incomplete release here rather
    // than after the models, with the device about to go down.
    verification::require_speech_bundle(repository, &options.repo, installed.is_none())?;
    let role = match &installed {
        Some(installed) => installed.role.keep(options.provision.role)?,
        None => options.provision.role.unwrap_or_default(),
    };
    let is_sibling = role == Role::Sibling;
    if is_sibling && options.listening == Some(true) {
        return Err("A Sibling has no microphone: --enable-listening is for a Buddy".into());
    }
    if is_sibling && options.screen == ScreenChoice::On {
        return Err("A Sibling has no screen: --screen is for a Buddy".into());
    }
    let device = options.repo.join("target/release/fambuddy-device");
    if installed.is_some() {
        say(progress, "Existing FamBuddy found: upgrading it.")?;
        // Installations from before boot start was enabled are stopped after a reboot.
        let mut start = CommandSpec::new("systemctl").arg("start");
        for service in role.boot() {
            start = start.arg(*service);
        }
        host.run(&start)?;
        // No parent mute needed: the upgrade stops capture itself, as the updater does.
        // A Sibling has no agent to authenticate.
        if !is_sibling {
            verification::require_authenticated(host, &device, &paths.root.join("agent.json"))?;
        }
    } else {
        say(progress, "No FamBuddy here yet: installing.")?;
        if options.provision.app_origin.is_empty() {
            say(
                progress,
                &format!("No parent app given: pairing with {DEFAULT_APP_ORIGIN}. Use --app-origin https://<parent app> for your own."),
            )?;
        }
    }

    say(progress, "Checking the hardware...")?;
    let assets = repository.display_bundle_available(&options.repo);
    let facts = hardware::detect(repository, host, &paths.system, assets)?;
    if is_sibling {
        sibling::require_hardware(&facts)?;
    }
    let plan = plan(&facts, options.screen);
    let record = plan.record(&facts);
    let replace = installed.is_none() || options.redetect;
    let screen_chosen = options.screen != ScreenChoice::Auto;
    let before = installed.as_ref().and_then(Installed::screen);
    let wanted = if is_sibling {
        false
    } else if replace || screen_chosen {
        plan.screen.value
    } else {
        before.is_some()
    };

    // On-device AI where the hardware allows it (an upgrade keeps the installed choice
    // unless redetected) and the release carries the server. Its model comes first.
    let ai_allowed = if replace || is_sibling {
        plan.local_ai.value
    } else {
        installed
            .as_ref()
            .and_then(|i| i.agent["local_ai"].as_bool())
            .unwrap_or(plan.local_ai.value)
    };
    let (ai, ai_note) = if !ai_allowed {
        (None, None)
    } else if !local_ai::in_release(repository, &options.repo) {
        (None, Some(sibling::NO_SERVER))
    } else {
        say(
            progress,
            "Getting the on-device AI model (about 1 GB; this can take a while)...",
        )?;
        match local_ai::prepare_model(repository, host, &paths.system) {
            Ok(_) => (
                Some(AiServer {
                    dot_product: facts.dot_product,
                }),
                None,
            ),
            Err(_) => (None, Some(sibling::NO_MODEL)),
        }
    };
    // A Sibling exists for its on-device AI: nothing is installed or changed without it.
    if let (true, None) = (is_sibling, ai) {
        return Err(sibling::unavailable(ai_note.unwrap_or(sibling::NO_SERVER)));
    }

    // Reading with the camera wherever capture has a camera: the detected one, or on an
    // upgrade the installed one. Its packages come before anything is stopped.
    let camera = if is_sibling {
        None
    } else if replace {
        plan.camera.value.clone()
    } else {
        installed.as_ref().and_then(|i| i.camera.clone())
    };
    let reading_ready = camera.is_some() && {
        say(
            progress,
            "Installing the offline text reader for the camera...",
        )?;
        reading::prepare(host).is_ok()
    };

    say(progress, "Getting the speech models...")?;
    let voice = options.repo.join("models/voice");
    // An upgrade reuses the installed voice when it is complete and verifies.
    let installed_models = paths.application.join("models");
    let reuse = installed.is_some()
        && VOICE_ARTIFACTS
            .iter()
            .all(|(name, _)| ModelRepository::exists(repository, &installed_models.join(name)))
        && models::validate_voice(repository, &installed_models).is_ok();
    let models = if reuse {
        installed_models
    } else {
        models::download_voice(repository, host, &voice)?;
        voice
    };
    // A Sibling never listens: it needs no speech recognition models.
    if installed.is_none() && !is_sibling {
        models::install_models(repository, host, &options.repo.join("models"))?;
    }

    let display = match (wanted, before) {
        (true, Some(uid)) => Some(uid),
        (true, None) => {
            say(progress, "Setting up the screen (this downloads the kiosk browser and can take a few minutes)...")?;
            Some(screen::prepare(repository, host, plan.wifi.value)?)
        }
        (false, _) => None,
    };
    let settings = HardwareSettings {
        speaker: plan.speaker.value.clone(),
        microphone: plan.microphone.value.clone(),
        camera: if is_sibling {
            None
        } else {
            plan.camera.value.clone()
        },
        display,
        local_ai: plan.local_ai.value,
        ai,
        reading: reading_ready,
        record: record.clone(),
        replace,
        screen_chosen,
    };
    let result = match &installed {
        None => {
            say(progress, "Installing FamBuddy...")?;
            let mut provision = options.provision.clone();
            provision.app_origin = app_origin.clone();
            provision.hardware = Some(settings.clone());
            provision.role = Some(role);
            provision::install_system(repository, host, &options.repo, &provision)
                .map(|_| ("installed".to_owned(), vec![]))
        }
        Some(_) => {
            say(progress, "Upgrading FamBuddy...")?;
            // Someone runs this at the device, so the home network it moved to is trusted
            // too, as on a fresh install; `--lan` still chooses exactly.
            let networks = if options.networks.is_empty() {
                let (networks, moved) = super::network::followed_networks(
                    repository,
                    host,
                    options.provision.interface.as_deref(),
                )?;
                if let Some(network) = moved {
                    say(
                        progress,
                        &format!("FamBuddy is now on home network {network}; allowing it too."),
                    )?;
                }
                networks
            } else {
                options.networks.clone()
            };
            upgrade::upgrade_stopping_capture(
                repository,
                host,
                &UpgradeOptions {
                    repo: options.repo.clone(),
                    hub_binary: options.repo.join("target/release/fambuddy-hub"),
                    device_binary: device,
                    models,
                    app_origin: options.provision.app_origin.clone(),
                    networks,
                    media: options.provision.media.clone(),
                    hardware: Some(settings.clone()),
                    role: Some(role),
                },
            )
            .map(|outcome| {
                (
                    format!("upgraded (backup: {})", outcome.backup.display()),
                    outcome.devices,
                )
            })
        }
    };
    let (outcome, devices) = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            // The installation or upgrade was undone; so is a screen set up for it.
            if display.is_some() && before.is_none() {
                let _ = screen::remove(repository, host);
            }
            return Err(error);
        }
    };
    if display.is_none() && before.is_some() {
        screen::remove(repository, host)?;
    }
    // The screen login restarts whenever a screen is shown or was: it turns the screen on
    // or off, and an upgrade's screen runs the new viewer and screen app.
    if display.is_some() || before.is_some() {
        screen::restart_login(host)?;
    }
    // Signed updates (docs/updates.md): nothing installs unless a parent asks or turns
    // automatic updates on.
    // A Sibling has no updater: the agent drives it. It upgrades by running this again.
    if !is_sibling
        && ConfigurationRepository::exists(repository, &paths.units.join(upgrade::UPDATER[1]))
    {
        host.run(&CommandSpec::new("systemctl").arg("daemon-reload"))?;
        host.run(
            &CommandSpec::new("systemctl")
                .arg("enable")
                .arg("--now")
                .arg(upgrade::UPDATER[1])
                .arg(upgrade::UPDATER[2]),
        )?;
    }
    // The on-device AI service starts now (and at boot), or stops where it is not wanted.
    // A new Sibling's install already started it.
    let fresh_sibling = is_sibling && installed.is_none();
    if !fresh_sibling
        && (ai.is_some()
            || ConfigurationRepository::exists(
                repository,
                &paths.units.join(crate::domain::local_ai::UNIT),
            ))
    {
        local_ai::activate(host, ai)?;
    }
    // Only the administrator's explicit flag turns the microphone service on or off.
    match options.listening {
        Some(true) => upgrade::enable_listening(repository, host, &options.repo)?,
        Some(false) => upgrade::disable_listening(repository, host)?,
        None => {}
    }
    if let (true, Some(server)) = (is_sibling, ai) {
        return Ok(sibling::summary(&facts, &outcome, server));
    }
    // What agent.json now holds: the same merge the install and upgrade applied.
    let mut after = installed
        .as_ref()
        .map_or_else(|| Value::Object(Default::default()), |i| i.agent.clone());
    if let Some(agent) = after.as_object_mut() {
        apply_agent(agent, &settings);
    }
    Ok(summary(Report {
        facts: &facts,
        plan: &plan,
        outcome,
        replace,
        before: installed.as_ref().map(|i| &i.agent),
        after,
        record: &record,
        ai,
        ai_note,
        reading: camera.is_some().then_some(reading_ready),
        listening: options.listening,
        devices,
    }))
}
/// What the run did, for the person at the terminal.
struct Report<'a> {
    facts: &'a HardwareFacts,
    plan: &'a HardwarePlan,
    outcome: String,
    replace: bool,
    before: Option<&'a Value>,
    after: Value,
    record: &'a Value,
    ai: Option<AiServer>,
    /// Why on-device AI is off although the hardware allows it.
    ai_note: Option<&'a str>,
    /// With a camera: whether the text reader for it is ready.
    reading: Option<bool>,
    /// What `--enable-listening` or `--disable-listening` did, if given.
    listening: Option<bool>,
    /// Kept sound devices the upgrade moved off a card number.
    devices: Vec<String>,
}
fn summary(report: Report<'_>) -> String {
    let Report {
        facts, plan, after, ..
    } = &report;
    let memory = memory_label(facts.memory_mib);
    let mut lines = vec![format!(
        "FamBuddy {} on {} ({memory} RAM).",
        report.outcome, facts.model
    )];
    let mut row = |name: &str, state: &str, reason: &str| {
        lines.push(format!("  {name:<19}{state} ({reason})"));
    };
    let speaker = after["speaker"].as_str().unwrap_or(&plan.speaker.value);
    if speaker == plan.speaker.value {
        row("Speaker:", speaker, &plan.speaker.reason);
    } else {
        row(
            "Speaker:",
            speaker,
            &format!(
                "kept; detected {}: {}",
                plan.speaker.value, plan.speaker.reason
            ),
        );
    }
    let kept = if report.replace {
        ""
    } else {
        "; capture settings kept, --redetect uses it"
    };
    row(
        "Microphone:",
        &plan.microphone.value,
        &format!("{}{kept}", plan.microphone.reason),
    );
    row(
        "Camera:",
        plan.camera.value.as_deref().unwrap_or("off"),
        &format!("{}{kept}", plan.camera.reason),
    );
    let screen = after["display_enabled"].as_bool().unwrap_or(false);
    if screen == plan.screen.value {
        row("Screen:", on(screen), &plan.screen.reason);
    } else {
        row(
            "Screen:",
            on(screen),
            &format!(
                "kept; detected {}: {}; --screen, --no-screen or --redetect change it",
                on(plan.screen.value),
                plan.screen.reason
            ),
        );
    }
    row(
        "Wi-Fi from screen:",
        on(screen && plan.wifi.value),
        &plan.wifi.reason,
    );
    let reason = &plan.local_ai.reason;
    match (report.ai, report.ai_note) {
        (Some(server), _) => row(
            "On-device AI:",
            "on",
            &format!(
                "{reason}; {} build, needs a FamBuddy license with On-device AI to answer",
                if server.dot_product {
                    "Armv8.2"
                } else {
                    "Armv8"
                }
            ),
        ),
        (None, Some(note)) => row(
            "On-device AI:",
            "off",
            &format!("allowed ({reason}), but {note}"),
        ),
        (None, None) => row("On-device AI:", "off", reason),
    }
    match report.reading {
        Some(true) => row("Reading:", "on", &plan.reading.reason),
        Some(false) => row(
            "Reading:",
            "off",
            "the offline text reader could not be installed or checked; run the installer again",
        ),
        None => row("Reading:", "off", "needs a camera"),
    }
    let changed = report
        .before
        .map(|agent| changes(agent, report.record))
        .unwrap_or_default();
    if !changed.is_empty() && after.get("hardware") != Some(report.record) {
        lines.push(format!(
            "Hardware changed since these settings were chosen ({}). Settings kept; run again with --redetect to use the new hardware.",
            changed.join("; ")
        ));
    }
    for device in &report.devices {
        lines.push(format!(
            "Sound device kept by card number, which changes when cards are renumbered: {device}."
        ));
    }
    lines.push(match report.listening {
        Some(true) => "  Listening:         on (turned on with --enable-listening; Buddy listens only while a parent has listening on in the app)".into(),
        Some(false) => "  Listening:         off (turned off with --disable-listening; --enable-listening turns it on)".into(),
        None => "Listening and the camera stay off until a parent pairs Buddy and turns them on, and the microphone service runs only after --enable-listening (docs/fambuddy-pi-security.md).".into(),
    });
    lines.join("\n")
}
