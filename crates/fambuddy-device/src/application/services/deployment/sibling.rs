//! The Sibling role (docs/platform-build-deploy.md#install-a-sibling): a headless Buddy
//! that runs only the hub and the on-device AI server. It has no agent, capture,
//! indicator, screen, sound or camera units and no updater (the updater is driven by the
//! agent; a Sibling is upgraded by running the installer again).
use super::{hardware, local_ai};
use crate::{
    application::ports::deployment::{
        ConfigurationRepository, DeploymentHost, DeploymentRepository,
    },
    domain::{
        deployment::{InstallationPaths, Role},
        hardware::{memory_label, plan, HardwareFacts, ScreenChoice, LOCAL_AI_MEMORY_MIB},
        local_ai::AiServer,
    },
    Result,
};
use std::path::{Path, PathBuf};

/// Why on-device AI is off although the hardware allows it (`install-system --auto`).
pub const NO_SERVER: &str = "this release has no on-device AI server";
pub const NO_MODEL: &str =
    "its model could not be downloaded and verified; run the installer again";

/// The installed role, from `hub.env`: a Buddy when it names none.
pub fn installed<R: ConfigurationRepository>(repository: &R, root: &Path) -> Result<Role> {
    Role::from_environment(&repository.text(&root.join("hub.env"))?)
}
/// The hardware runs on-device AI (the same rule as a Buddy's hardware plan), or the
/// refusal that says what a Sibling needs.
pub fn require_hardware(facts: &HardwareFacts) -> Result<()> {
    if plan(facts, ScreenChoice::Off).local_ai.value {
        return Ok(());
    }
    Err(format!(
        "A Sibling needs on-device AI: a 64-bit device with at least {} of memory; this one has {}.",
        memory_label(LOCAL_AI_MEMORY_MIB),
        memory_label(facts.memory_mib)
    )
    .into())
}
/// The refusal when the hardware allows on-device AI but it cannot be set up.
pub fn unavailable(note: &str) -> crate::Error {
    format!("A Sibling needs on-device AI, but {note}.").into()
}
/// For an install without detected hardware settings (`install-system --role sibling`):
/// checks the hardware and the release, and gets the verified model, before anything
/// is installed.
pub fn prepare_ai<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    repo: &Path,
) -> Result<AiServer> {
    let system = repository.paths().system.clone();
    let facts = hardware::detect(repository, host, &system, false)?;
    require_hardware(&facts)?;
    if !local_ai::in_release(repository, repo) {
        return Err(unavailable(NO_SERVER));
    }
    local_ai::prepare_model(repository, host, &system).map_err(|_| unavailable(NO_MODEL))?;
    Ok(AiServer {
        dot_product: facts.dot_product,
    })
}
/// The units a Sibling installs: the firewall, the hub and the on-device AI service.
pub fn units(server: AiServer) -> Vec<(String, String)> {
    ["fambuddy-hub.service", "fambuddy-firewall.service"]
        .into_iter()
        .map(|name| {
            (
                name.to_owned(),
                format!("devices/fambuddy/linux/systemd/{name}"),
            )
        })
        .chain(local_ai::units(Some(server)))
        .collect()
}
/// The drop-ins a Sibling installs besides the hub's provider hosts: where the hub asks
/// the on-device AI, and the server build for this CPU. No sound or camera access.
pub fn dropins(paths: &InstallationPaths, server: AiServer) -> Vec<(PathBuf, String)> {
    local_ai::dropins(paths, Some(server))
}
/// What `install-system --auto` did for a Sibling, for the person at the terminal.
pub fn summary(facts: &HardwareFacts, outcome: &str, server: AiServer) -> String {
    [
        format!(
            "FamBuddy Sibling {outcome} on {} ({} RAM).",
            facts.model,
            memory_label(facts.memory_mib)
        ),
        format!(
            "  On-device AI:      on ({} build, needs a FamBuddy license with On-device AI to answer)",
            if server.dot_product { "Armv8.2" } else { "Armv8" }
        ),
        "A Sibling runs only the hub and the on-device AI: it has no microphone, speaker, camera or screen. Upgrade it by running the installer again.".to_owned(),
    ]
    .join("\n")
}
