//! `install-system --auto`, the one-command Pi install: install or upgrade, whichever
//! the device needs, with speaker, microphone, camera, screen, Wi-Fi and on-device AI
//! chosen from the detected hardware. Upgrades keep every installed setting unless the
//! administrator asks to `--redetect` (or picks `--screen` / `--no-screen`).
use super::{hardware, local_ai, models, provision, reading, screen, upgrade, verification};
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
        })
    } else {
        None
    };
    if installed.is_none() && options.provision.app_origin.is_empty() {
        return Err("A new installation needs your parent app's address: add --app-origin https://<parent app>".into());
    }
    let device = options.repo.join("target/release/fambuddy-device");
    if installed.is_some() {
        say(progress, "Existing FamBuddy found: upgrading it.")?;
        verification::require_muted(host, &device, &paths.root.join("agent.json"))?;
    } else {
        say(progress, "No FamBuddy here yet: installing.")?;
    }

    say(progress, "Checking the hardware...")?;
    let assets = repository.display_bundle_available(&options.repo);
    let facts = hardware::detect(repository, host, &paths.system, assets)?;
    let plan = plan(&facts, options.screen);
    let record = plan.record(&facts);
    let replace = installed.is_none() || options.redetect;
    let screen_chosen = options.screen != ScreenChoice::Auto;
    let before = installed.as_ref().and_then(Installed::screen);
    let wanted = if replace || screen_chosen {
        plan.screen.value
    } else {
        before.is_some()
    };

    // On-device AI where the hardware allows it (an upgrade keeps the installed choice
    // unless redetected) and the release carries the server. Its model comes first.
    let ai_allowed = if replace {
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
        (None, Some("this release has no on-device AI server"))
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
            Err(_) => (
                None,
                Some("its model could not be downloaded and verified; run the installer again"),
            ),
        }
    };

    // Reading with the camera wherever capture has a camera: the detected one, or on an
    // upgrade the installed one. Its packages come before anything is stopped.
    let camera = if replace {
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
    if installed.is_none() {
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
        camera: plan.camera.value.clone(),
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
            provision.hardware = Some(settings.clone());
            provision::install_system(repository, host, &options.repo, &provision)
                .map(|_| "installed".to_owned())
        }
        Some(_) => {
            say(progress, "Upgrading FamBuddy...")?;
            upgrade::upgrade(
                repository,
                host,
                &UpgradeOptions {
                    repo: options.repo.clone(),
                    hub_binary: options.repo.join("target/release/fambuddy-hub"),
                    device_binary: device,
                    models,
                    app_origin: options.provision.app_origin.clone(),
                    networks: options.networks.clone(),
                    media: options.provision.media.clone(),
                    hardware: Some(settings.clone()),
                },
            )
            .map(|outcome| format!("upgraded (backup: {})", outcome.backup.display()))
        }
    };
    let outcome = match result {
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
    if display.is_some() != before.is_some() {
        screen::restart_login(host)?;
    }
    // Signed updates (docs/updates.md): nothing installs unless a parent asks or turns
    // automatic updates on.
    if ConfigurationRepository::exists(repository, &paths.units.join(upgrade::UPDATER[1])) {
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
    if ai.is_some()
        || ConfigurationRepository::exists(
            repository,
            &paths.units.join(crate::domain::local_ai::UNIT),
        )
    {
        local_ai::activate(host, ai)?;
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
    lines.push(
        "Listening and the camera stay off until a parent pairs Buddy and turns them on (docs/fambuddy-pi-security.md).".into(),
    );
    lines.join("\n")
}
