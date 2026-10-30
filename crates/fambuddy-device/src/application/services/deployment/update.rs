//! The root updater: finds the newest release, verifies it against the built-in
//! release key, and installs it through the reviewed upgrade when the agent asks and
//! the Buddy is idle. The agent can only ask; it never chooses a version or a source.
use super::upgrade;
use crate::{
    application::ports::{
        deployment::{ConfigurationRepository, DeploymentRepository},
        update::{UpdateHost, UpdateRepository},
    },
    domain::{
        deployment::{CommandSpec, MediaOptions, UpgradeOptions},
        update::*,
    },
    Result,
};
use std::{path::Path, time::Duration};

/// Optional services that capture or show capture; stopped for the swap and restarted
/// afterwards if they were running. The indicator starts before capture, which needs it.
const LISTENING: [&str; 2] = ["fambuddy-indicator.service", "fambuddy-capture.service"];
/// The kiosk screen's login, restarted so it runs the new screen binary.
const SCREEN: &str = "getty@tty1.service";
const SCREEN_DROPIN: &str = "getty@tty1.service.d/buddy-screen.conf";

/// How long the updater waits for the Buddy to become idle before giving up until the
/// next request or check.
#[derive(Clone, Copy, Debug)]
pub struct Patience {
    pub poll: Duration,
    pub attempts: u32,
}
impl Default for Patience {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(5),
            attempts: 6 * 60 * 12,
        }
    }
}

pub struct Updater<'a, D, U, H> {
    pub installation: &'a D,
    pub updates: &'a U,
    pub host: &'a H,
    /// The base64 Ed25519 release public key; the built-in one outside tests.
    pub key: &'a str,
    pub patience: Patience,
}

/// The newest release whose checksum list verified against the release key.
struct Release {
    version: Version,
    digest: String,
}

/// A failed check: the network says nothing about a release, a failed verification
/// says the published release must not be trusted.
enum CheckError {
    Unreachable(crate::Error),
    Untrusted(crate::Error),
}

fn download<H: UpdateHost>(host: &H, url: &str, destination: &Path, limit: u64) -> Result<()> {
    let seconds = if limit > MAX_METADATA { 1800 } else { 60 };
    // The API wants its media type; release assets are plain downloads.
    let accept = if url.starts_with("https://api.github.com/") {
        "Accept: application/vnd.github+json"
    } else {
        "Accept: application/octet-stream"
    };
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
            .arg("20")
            .arg("--max-time")
            .arg(seconds.to_string())
            .arg("--max-filesize")
            .arg(limit.to_string())
            .arg("--header")
            .arg(accept)
            .arg("--output")
            .arg(destination.to_string_lossy())
            .arg(url)
            .with_timeout(seconds + 10),
    )?;
    Ok(())
}
fn asset(version: &Version, name: &str) -> String {
    format!(
        "https://github.com/{RELEASE_REPOSITORY}/releases/download/{}/{name}",
        version.tag()
    )
}

impl<D: DeploymentRepository, U: UpdateRepository, H: UpdateHost> Updater<'_, D, U, H> {
    fn installed(&self) -> Option<Version> {
        self.updates
            .installed_version()
            .ok()
            .flatten()
            .and_then(|tag| Version::parse(&tag).ok())
    }
    fn latest(&self, staging: &Path) -> std::result::Result<Release, CheckError> {
        let metadata = staging.join("latest.json");
        let sums = staging.join("SHA256SUMS");
        let signature = staging.join("SHA256SUMS.sig");
        let fetched: Result<(Vec<u8>, Vec<u8>, Version)> = (|| {
            download(
                self.host,
                &format!("https://api.github.com/repos/{RELEASE_REPOSITORY}/releases/latest"),
                &metadata,
                MAX_METADATA,
            )?;
            let body: serde_json::Value =
                serde_json::from_slice(&self.updates.read(&metadata, MAX_METADATA)?)?;
            let version = Version::parse(body["tag_name"].as_str().ok_or("Release has no tag")?)?;
            download(self.host, &asset(&version, "SHA256SUMS"), &sums, MAX_SUMS)?;
            download(
                self.host,
                &asset(&version, "SHA256SUMS.sig"),
                &signature,
                SIGNATURE_LENGTH as u64,
            )?;
            Ok((
                self.updates.read(&sums, MAX_SUMS)?,
                self.updates.read(&signature, SIGNATURE_LENGTH as u64)?,
                version,
            ))
        })();
        let (sums, signature, version) = fetched.map_err(CheckError::Unreachable)?;
        let digest =
            verify_release(self.key, &version, &sums, &signature).map_err(CheckError::Untrusted)?;
        Ok(Release { version, digest })
    }
    /// The updater command: `check_only` records what it found and installs nothing.
    pub fn execute(&self, check_only: bool) -> Result<UpdateStatus> {
        if check_only {
            self.check()
        } else {
            self.run()
        }
    }
    /// Checks for a newer verified release and records what it found for the agent.
    pub fn check(&self) -> Result<UpdateStatus> {
        let staging = self.updates.staging()?;
        let result = self.survey(&staging);
        let cleanup = self.updates.remove_staging(&staging);
        let (status, _) = result?;
        cleanup?;
        Ok(status)
    }
    fn survey(&self, staging: &Path) -> Result<(UpdateStatus, Release)> {
        let installed = self.installed();
        let tag = installed
            .as_ref()
            .map(|v| v.tag().to_owned())
            .unwrap_or_default();
        let release = match self.latest(staging) {
            Ok(release) => release,
            // Keep the last report; an outage is not a failed update.
            Err(CheckError::Unreachable(error)) => return Err(error),
            Err(CheckError::Untrusted(error)) => {
                self.updates.store_status(&UpdateStatus {
                    installed: tag,
                    available: String::new(),
                    state: UpdateState::Failed,
                })?;
                return Err(error);
            }
        };
        let failed = self.updates.failed_version()?;
        let status = UpdateStatus {
            installed: tag,
            available: release.version.tag().to_owned(),
            state: assess(installed.as_ref(), &release.version, failed.as_deref()),
        };
        self.updates.store_status(&status)?;
        Ok((status, release))
    }
    /// Checks, then installs the verified release if the agent asks for it and policy
    /// allows: a newer release, not one that already failed for an automatic update.
    pub fn run(&self) -> Result<UpdateStatus> {
        let staging = self.updates.staging()?;
        let result = self.check_and_apply(&staging);
        let cleanup = self.updates.remove_staging(&staging);
        let status = result?;
        cleanup?;
        Ok(status)
    }
    fn check_and_apply(&self, staging: &Path) -> Result<UpdateStatus> {
        let (status, release) = self.survey(staging)?;
        let request = self.updates.request().ok().flatten().unwrap_or_default();
        if !may_apply(status.state, &request) {
            return Ok(status);
        }
        let bundle = match self.unpack(staging, &release) {
            Ok(bundle) => bundle,
            Err(CheckError::Unreachable(error)) => return Err(error),
            Err(CheckError::Untrusted(error)) => return self.failed(&status, &release, error),
        };
        if !self.wait_until_idle() {
            return Ok(status);
        }
        self.install(&status, &release, &bundle)
    }
    /// Downloads the archive, checks it against the signed checksum and unpacks it.
    fn unpack(
        &self,
        staging: &Path,
        release: &Release,
    ) -> std::result::Result<std::path::PathBuf, CheckError> {
        let archive = staging.join(ARCHIVE);
        download(
            self.host,
            &asset(&release.version, ARCHIVE),
            &archive,
            MAX_ARCHIVE,
        )
        .map_err(CheckError::Unreachable)?;
        self.extract(staging, release, &archive)
            .map_err(CheckError::Untrusted)
    }
    fn extract(
        &self,
        staging: &Path,
        release: &Release,
        archive: &Path,
    ) -> Result<std::path::PathBuf> {
        if self.updates.digest(archive)? != release.digest {
            return Err("Release archive does not match its signed checksum".into());
        }
        let bundle = staging.join("bundle");
        self.host.run(
            &CommandSpec::new("tar")
                .arg("--extract")
                .arg("--gzip")
                .arg("--no-same-owner")
                .arg("--file")
                .arg(archive.to_string_lossy())
                .arg("--directory")
                .arg(bundle.to_string_lossy())
                .with_timeout(600),
        )?;
        let mut check = CommandSpec::new("sha256sum")
            .arg("--check")
            .arg("--strict")
            .arg("--quiet")
            .arg("SHA256SUMS")
            .with_timeout(600);
        check.cwd = Some(bundle.clone());
        self.host.run(&check)?;
        let recorded = self.updates.read(&bundle.join("VERSION"), 64)?;
        if std::str::from_utf8(&recorded)?.trim() != release.version.tag() {
            return Err("Release archive is for another version".into());
        }
        self.updates
            .prepare_bundle(&bundle, &self.installation.paths().application)?;
        Ok(bundle)
    }
    /// Waits for the agent to report the Buddy idle and the indicator to agree. Returns
    /// false if the request is withdrawn or the Buddy stays busy too long.
    fn wait_until_idle(&self) -> bool {
        for attempt in 0..self.patience.attempts {
            if attempt > 0 && self.host.pause(self.patience.poll).is_err() {
                return false;
            }
            let Ok(Some(request)) = self.updates.request() else {
                return false;
            };
            if !request.apply {
                return false;
            }
            if request.idle && !busy(self.updates.indicator().as_deref()) {
                return true;
            }
        }
        false
    }
    fn active(&self, service: &str) -> bool {
        self.host
            .run(
                &CommandSpec::new("systemctl")
                    .arg("is-active")
                    .arg("--quiet")
                    .arg(service)
                    .unchecked()
                    .with_timeout(10),
            )
            .is_ok_and(|output| output.success)
    }
    fn install(
        &self,
        status: &UpdateStatus,
        release: &Release,
        bundle: &Path,
    ) -> Result<UpdateStatus> {
        self.updates.store_status(&UpdateStatus {
            state: UpdateState::Installing,
            ..status.clone()
        })?;
        let running = LISTENING
            .into_iter()
            .filter(|service| self.active(service))
            .collect::<Vec<_>>();
        let paths = self.installation.paths();
        let screen =
            ConfigurationRepository::exists(self.installation, &paths.units.join(SCREEN_DROPIN))
                && self.active(SCREEN);
        // Nothing may listen while services are replaced: capture first, then its light.
        let mut stop = CommandSpec::new("systemctl").arg("stop");
        for service in running.iter().rev() {
            stop = stop.arg(*service);
        }
        let stopped = if running.is_empty() {
            Ok(())
        } else {
            self.host.run(&stop).map(|_| ())
        };
        let result = stopped.and_then(|_| {
            upgrade::upgrade_release(
                self.installation,
                self.host,
                &UpgradeOptions {
                    repo: bundle.to_owned(),
                    hub_binary: bundle.join("target/release/fambuddy-hub"),
                    device_binary: bundle.join("target/release/fambuddy-device"),
                    models: paths.application.join("models"),
                    app_origin: String::new(),
                    networks: vec![],
                    media: MediaOptions::default(),
                    hardware: None,
                },
            )
        });
        // Restore what was running, on the new release or the rolled-back one.
        let mut restored = Ok(());
        for service in running {
            if let Err(error) = self
                .host
                .run(&CommandSpec::new("systemctl").arg("start").arg(service))
            {
                restored = Err(error);
            }
        }
        if screen {
            let _ = self
                .host
                .run(&CommandSpec::new("systemctl").arg("restart").arg(SCREEN));
        }
        match result {
            Ok(_) => {
                self.updates.store_failed_version(None)?;
                let installed = UpdateStatus {
                    installed: release.version.tag().to_owned(),
                    available: release.version.tag().to_owned(),
                    state: UpdateState::Current,
                };
                self.updates.store_status(&installed)?;
                restored?;
                Ok(installed)
            }
            Err(error) => self.failed(status, release, error),
        }
    }
    fn failed(
        &self,
        status: &UpdateStatus,
        release: &Release,
        error: crate::Error,
    ) -> Result<UpdateStatus> {
        self.updates
            .store_failed_version(Some(release.version.tag()))?;
        self.updates.store_status(&UpdateStatus {
            state: UpdateState::Failed,
            ..status.clone()
        })?;
        Err(error)
    }
}
