//! The on-device AI service (docs/local-ai.md): set up only where the hardware plan allows
//! on-device AI, the release carries the llama.cpp server and the pinned model verifies.
//! The model is downloaded before any downtime; the unit and drop-ins go in with the
//! install or upgrade (and roll back with it); the service starts afterwards.
use super::models;
use crate::{
    application::ports::deployment::{ConfigurationRepository, DeploymentHost, ModelRepository},
    domain::{
        deployment::{CommandSpec, InstallationPaths},
        local_ai::*,
    },
    Result,
};
use std::path::{Path, PathBuf};

/// How long the model (about 1 GB) may take to download.
const MODEL_DOWNLOAD_SECONDS: u64 = 3600;

/// The release in `repo` carries both server builds.
pub fn in_release<R: ConfigurationRepository>(repository: &R, repo: &Path) -> bool {
    [SERVER, SERVER_DOT_PRODUCT]
        .iter()
        .all(|server| repository.exists(&repo.join("target/native").join(server)))
}

/// The verified model below `system`, downloading it when it is missing or does not
/// verify. A download that does not match the pinned checksum is never kept.
pub fn prepare_model<R: ModelRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    system: &Path,
) -> Result<PathBuf> {
    let directory = system.join(MODEL_DIRECTORY);
    let model = directory.join(MODEL_FILE);
    if repository.exists(&model) && repository.digest(&model)? == MODEL_SHA256 {
        return Ok(model);
    }
    repository.prepare(&directory)?;
    let stage = repository.create_stage(&directory)?;
    let result: Result<()> = (|| {
        let downloaded = stage.join(MODEL_FILE);
        models::fetch(host, MODEL_URL, &downloaded, MODEL_DOWNLOAD_SECONDS)?;
        if repository.digest(&downloaded)? != MODEL_SHA256 {
            return Err("On-device AI model checksum failed".into());
        }
        repository.promote(&downloaded, &model)
    })();
    let cleanup = repository.remove_stage(&stage);
    result?;
    cleanup?;
    Ok(model)
}

/// The unit to install with this install or upgrade (for `Some` server).
pub fn units(server: Option<AiServer>) -> Vec<(String, String)> {
    server
        .map(|_| (UNIT.to_owned(), UNIT_SOURCE.to_owned()))
        .into_iter()
        .collect()
}

/// The drop-ins: the hub's address of the server (empty without one) and the server
/// build for this CPU.
pub fn dropins(paths: &InstallationPaths, server: Option<AiServer>) -> Vec<(PathBuf, String)> {
    let mut dropins = vec![(paths.units.join(HUB_DROPIN), hub_dropin(server.is_some()))];
    if let Some(server) = server {
        dropins.push((
            paths.units.join(SERVER_DROPIN),
            server_dropin(server.dot_product),
        ));
    }
    dropins
}

/// After a successful install or upgrade: start the service (and at every boot), or
/// stop and disable it where it is no longer wanted. The on-device AI is optional, so a
/// failure here never undoes the installation; the hub sees it as not running.
pub fn activate<H: DeploymentHost>(host: &H, server: Option<AiServer>) -> Result<()> {
    let action = if server.is_some() {
        "enable"
    } else {
        "disable"
    };
    host.run(&CommandSpec::new("systemctl").arg("daemon-reload"))?;
    host.run(
        &CommandSpec::new("systemctl")
            .arg(action)
            .arg("--now")
            .arg(UNIT)
            .unchecked()
            .with_timeout(120),
    )?;
    Ok(())
}

/// After an upgrade that did not choose hardware settings (the signed updater): an
/// installed service restarts on the new server build.
pub fn restart<H: DeploymentHost>(host: &H) -> Result<()> {
    host.run(
        &CommandSpec::new("systemctl")
            .arg("try-restart")
            .arg(UNIT)
            .unchecked()
            .with_timeout(120),
    )?;
    Ok(())
}
