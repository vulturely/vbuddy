//! Validate installed inputs before native capture or network activity.
pub use crate::domain::commands::GatewayMaterial;
use crate::{
    application::ports::startup::RuntimeRepository, domain::configuration::Configuration, Result,
};
use std::path::Path;
pub fn configuration(files: &impl RuntimeRepository, path: &Path) -> Result<Configuration> {
    let config: Configuration = serde_json::from_slice(&files.read(path, 65536)?)?;
    config.validate()?;
    Ok(config)
}
pub fn gateway_material(
    files: &impl RuntimeRepository,
    config: &Configuration,
) -> Result<GatewayMaterial> {
    let text = String::from_utf8(files.read(&config.credential_file, 8192)?)?;
    let credential = text.trim();
    if !credential.starts_with("vrd_") || credential.chars().any(char::is_whitespace) {
        return Err("Invalid paired credential".into());
    }
    Ok(GatewayMaterial {
        credential: credential.into(),
        certificate: files.read(&config.ca, 131072)?,
    })
}

/// Validate agent-only privileges and pinned offline voice before opening sockets,
/// connecting to the gateway, or authorizing any playback. Capture-only legacy
/// configuration remains accepted by `configuration`.
pub fn agent_configuration(
    files: &impl RuntimeRepository,
    models: &impl crate::application::ports::deployment::ModelRepository,
    path: &Path,
) -> Result<Configuration> {
    let config = configuration(files, path)?;
    if config.capture_uid == 0 {
        return Err("A dedicated non-root capture UID is required".into());
    }
    let directory = config
        .voice_model
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or("Offline voice directory required")?;
    let pinned =
        crate::application::services::deployment::models::validate_voice(models, directory)?;
    if pinned != config.voice_model {
        return Err("Configured offline voice must use the pinned model".into());
    }
    Ok(config)
}
