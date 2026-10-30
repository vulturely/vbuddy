//! Explicit provisioning of checksum-pinned offline models; never called by capture.
use crate::{
    application::ports::deployment::{DeploymentHost, ModelRepository},
    domain::deployment::{CommandSpec, VOICE_ARTIFACTS, VOICE_MODEL, VOSK_ARTIFACTS},
    Result,
};
use std::path::{Path, PathBuf};
const VOICE_SOURCE: &str =
    "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ljspeech/medium/";
pub fn validate_voice<R: ModelRepository>(repository: &R, directory: &Path) -> Result<PathBuf> {
    for (name, expected) in VOICE_ARTIFACTS {
        if repository.digest(&directory.join(name))? != expected {
            return Err(format!("Offline voice checksum mismatch: {name}").into());
        }
    }
    if repository.model_json(&directory.join(format!("{VOICE_MODEL}.json")))?["audio"]
        ["sample_rate"]
        .as_u64()
        != Some(22050)
    {
        return Err("Unexpected offline voice sample rate".into());
    }
    Ok(directory.join(VOICE_MODEL))
}
fn download<H: DeploymentHost>(host: &H, url: &str, destination: &Path) -> Result<()> {
    fetch(host, url, destination, 600)
}
/// Downloads one file over HTTPS only, within `seconds`.
pub(super) fn fetch<H: DeploymentHost>(
    host: &H,
    url: &str,
    destination: &Path,
    seconds: u64,
) -> Result<()> {
    host.run(
        &CommandSpec::new("curl")
            .arg("--fail")
            .arg("--silent")
            .arg("--show-error")
            .arg("--location")
            .arg("--proto")
            .arg("=https")
            .arg("--proto-redir")
            .arg("=https")
            .arg("--tlsv1.2")
            .arg("--connect-timeout")
            .arg("30")
            .arg("--max-time")
            .arg(seconds.to_string())
            .arg("--output")
            .arg(destination.to_string_lossy())
            .arg(url)
            .with_timeout(seconds + 10),
    )?;
    Ok(())
}
pub fn download_voice<R: ModelRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    directory: &Path,
) -> Result<PathBuf> {
    repository.prepare(directory)?;
    if VOICE_ARTIFACTS
        .iter()
        .all(|(name, _)| repository.exists(&directory.join(name)))
    {
        return validate_voice(repository, directory);
    }
    let stage = repository.create_stage(directory)?;
    let result: Result<PathBuf> = (|| {
        for (name, _) in VOICE_ARTIFACTS {
            download(host, &format!("{VOICE_SOURCE}{name}"), &stage.join(name))?;
        }
        validate_voice(repository, &stage)?;
        for (name, _) in VOICE_ARTIFACTS {
            repository.promote(&stage.join(name), &directory.join(name))?;
        }
        validate_voice(repository, directory)
    })();
    let cleanup = repository.remove_stage(&stage);
    let path = result?;
    cleanup?;
    Ok(path)
}
pub fn install_models<R: ModelRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    directory: &Path,
) -> Result<Vec<String>> {
    repository.prepare(directory)?;
    let mut installed = vec![];
    for (name, expected) in VOSK_ARTIFACTS {
        let archive = directory.join(format!("{name}.zip"));
        if !repository.exists(&archive) {
            let stage = repository.create_stage(directory)?;
            let downloaded = stage.join(format!("{name}.zip"));
            let result: Result<()> = (|| {
                download(
                    host,
                    &format!("https://alphacephei.com/vosk/models/{name}.zip"),
                    &downloaded,
                )?;
                if repository.digest(&downloaded)? != expected {
                    return Err("Model archive checksum failed".into());
                }
                repository.promote(&downloaded, &archive)
            })();
            let cleanup = repository.remove_stage(&stage);
            result?;
            cleanup?;
        }
        if repository.digest(&archive)? != expected {
            return Err(format!("Model archive checksum failed: {name}").into());
        }
        repository.extract(&archive, directory, name)?;
        installed.push(name.into());
    }
    Ok(installed)
}
