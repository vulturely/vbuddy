//! Signed over-the-air updates: release versions, the signed checksum list, and the
//! small files the root updater and the sandboxed agent exchange. No platform I/O.
//!
//! Trust model: CI signs `"vbuddy-release <tag>\n"` followed by the release's
//! `SHA256SUMS` with an Ed25519 key kept in a repository secret. The device has only
//! the public key below, so a release is accepted only when that signature verifies for
//! the very tag being installed, the archive matches the signed checksum, and the tag
//! is newer than the installed one. The GitHub API only says which tag is latest; it
//! cannot choose what gets installed.
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, fmt, path::PathBuf};

/// The Ed25519 public key that signs releases, as base64 of the raw 32-byte key.
///
/// This placeholder is deliberately not a key: a build that still carries it refuses
/// every update. Run `scripts/release/generate-signing-key.sh`, store the private key
/// it prints in the `VBUDDY_RELEASE_SIGNING_KEY` repository secret, and paste the
/// public key it prints here. See docs/updates.md for rotation.
pub const RELEASE_PUBLIC_KEY: &str = "2F811apTDprEuyl47sIoInjXoMdg0DclKpOWdAfDDxA=";
/// Marks a build with no release key configured.
pub const PLACEHOLDER_KEY: &str = "UNCONFIGURED-RELEASE-KEY-SEE-docs/updates.md";
/// The only repository releases come from.
pub const RELEASE_REPOSITORY: &str = "vulturely/vbuddy";
/// The release archive the Pi installs, as named in `SHA256SUMS`.
pub const ARCHIVE: &str = "vbuddy-raspberry-pi-aarch64.tar.gz";
/// Bounds for every downloaded file.
pub const MAX_METADATA: u64 = 1024 * 1024;
pub const MAX_SUMS: u64 = 4096;
pub const SIGNATURE_LENGTH: usize = 64;
pub const MAX_ARCHIVE: u64 = 1024 * 1024 * 1024;
/// Bounds for the files the agent and updater exchange.
pub const MAX_EXCHANGE: u64 = 4096;

/// A release tag such as `v0.1.57`: `v` and one to four numeric parts.
#[derive(Clone, Debug)]
pub struct Version {
    tag: String,
    parts: [u32; 4],
}
impl Version {
    pub fn parse(tag: &str) -> crate::Result<Self> {
        let invalid = || crate::Error::from("Invalid release version");
        let mut parts = [0; 4];
        for (index, part) in tag
            .strip_prefix('v')
            .ok_or_else(invalid)?
            .split('.')
            .enumerate()
        {
            if index == parts.len()
                || part.is_empty()
                || part.len() > 9
                || !part.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(invalid());
            }
            parts[index] = part.parse()?;
        }
        Ok(Self {
            tag: tag.to_owned(),
            parts,
        })
    }
    pub fn tag(&self) -> &str {
        &self.tag
    }
}
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.tag)
    }
}
impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.parts == other.parts
    }
}
impl Eq for Version {}
impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.parts.cmp(&other.parts)
    }
}

/// The bytes CI signs: binding the tag stops an old signed release being replayed
/// under a newer tag.
pub fn signed_message(version: &Version, sums: &[u8]) -> Vec<u8> {
    let mut message = format!("vbuddy-release {}\n", version.tag()).into_bytes();
    message.extend_from_slice(sums);
    message
}

/// The archive's SHA-256 from a `sha256sum` listing. Malformed or repeated entries fail.
pub fn archive_digest(sums: &[u8]) -> crate::Result<String> {
    if sums.len() as u64 > MAX_SUMS {
        return Err("Release checksum list too large".into());
    }
    let text = std::str::from_utf8(sums)?;
    let mut found = None;
    for line in text.lines() {
        let (hash, name) = line
            .split_once("  ")
            .or_else(|| line.split_once(" *"))
            .ok_or("Malformed release checksum list")?;
        if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("Malformed release checksum list".into());
        }
        if name == ARCHIVE {
            if found.is_some() {
                return Err("Repeated release archive checksum".into());
            }
            found = Some(hash.to_owned());
        }
    }
    found.ok_or_else(|| "Release archive checksum missing".into())
}

/// The base64 public key as raw bytes; the placeholder and malformed keys fail closed.
pub fn public_key(encoded: &str) -> crate::Result<[u8; 32]> {
    use base64::Engine;
    if encoded == PLACEHOLDER_KEY {
        return Err("No release key is configured in this build; updates are refused".into());
    }
    base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()
        .and_then(|key| <[u8; 32]>::try_from(key).ok())
        .ok_or_else(|| "Invalid release public key".into())
}

/// Verifies the Ed25519 signature over the tag and checksum list, then returns the
/// signed archive checksum.
#[cfg(all(feature = "linux", target_os = "linux"))]
pub fn verify_release(
    key: &str,
    version: &Version,
    sums: &[u8],
    signature: &[u8],
) -> crate::Result<String> {
    let key = public_key(key)?;
    if signature.len() != SIGNATURE_LENGTH {
        return Err("Invalid release signature".into());
    }
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(&signed_message(version, sums), signature)
        .map_err(|_| "Release signature does not match the release key")?;
    archive_digest(sums)
}

/// What the updater last saw, written for the agent to report to the hub.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    /// The installed version is unknown (a local build), so nothing can be compared.
    #[default]
    Unknown,
    Current,
    Available,
    Installing,
    Failed,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateStatus {
    pub installed: String,
    pub available: String,
    pub state: UpdateState,
}
impl UpdateStatus {
    /// Parses a status file, accepting only release tags or empty versions.
    pub fn parse(body: &[u8]) -> crate::Result<Self> {
        if body.len() as u64 > MAX_EXCHANGE {
            return Err("Update status too large".into());
        }
        let status: Self = serde_json::from_slice(body)?;
        for version in [&status.installed, &status.available] {
            if !version.is_empty() {
                Version::parse(version)?;
            }
        }
        Ok(status)
    }
}

/// What the agent asks of the updater. It can never name a version or a source: the
/// updater installs only the newest release it verified itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequest {
    pub apply: bool,
    /// The parent's automatic switch rather than "update now". Automatic updates do not
    /// retry a release that already failed to install.
    pub automatic: bool,
    /// Nobody is talking to the Buddy, it is not speaking and no live talk/view is on.
    pub idle: bool,
}
impl UpdateRequest {
    pub fn parse(body: &[u8]) -> crate::Result<Self> {
        if body.len() as u64 > MAX_EXCHANGE {
            return Err("Update request too large".into());
        }
        Ok(serde_json::from_slice(body)?)
    }
}

/// Indicator states during which an update would cut off speech or a parent's live
/// talk/view, or a page being read. Missing or stale states are not busy: the agent is
/// not running.
pub fn busy(indicator: Option<&str>) -> bool {
    matches!(
        indicator,
        Some("speaking" | "live-talk" | "live-view" | "reading")
    )
}

/// Compares the newest verified release with the installed one.
pub fn assess(installed: Option<&Version>, latest: &Version, failed: Option<&str>) -> UpdateState {
    match installed {
        None => UpdateState::Unknown,
        Some(installed) if latest <= installed => UpdateState::Current,
        Some(_) if failed == Some(latest.tag()) => UpdateState::Failed,
        Some(_) => UpdateState::Available,
    }
}

/// Whether a request may install the assessed release: automatic updates never retry a
/// release that failed; a parent's "update now" may.
pub fn may_apply(state: UpdateState, request: &UpdateRequest) -> bool {
    request.apply
        && match state {
            UpdateState::Available => true,
            UpdateState::Failed => !request.automatic,
            _ => false,
        }
}

/// Where the updater keeps and exchanges its files.
#[derive(Clone, Debug)]
pub struct UpdatePaths {
    /// Written by the agent; read (never trusted for a version or URL) by the updater.
    pub request: PathBuf,
    /// The agent's indicator state, re-checked just before installing.
    pub indicator: PathBuf,
    /// Root-owned and world-readable, for the agent.
    pub status: PathBuf,
    /// Root-only downloads and the failed-release record.
    pub state: PathBuf,
    /// The installed release, recorded from the archive's VERSION file.
    pub installed: PathBuf,
}
impl Default for UpdatePaths {
    fn default() -> Self {
        Self {
            request: "/run/fambuddy/update-request".into(),
            indicator: "/run/fambuddy/state".into(),
            status: "/run/fambuddy-updater/status.json".into(),
            state: "/var/lib/fambuddy-updater".into(),
            installed: "/opt/fambuddy/VERSION".into(),
        }
    }
}

/// What the hub holds for this device: the parent's choices and the last report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// A parent turned automatic updates on (off by default).
    pub automatic: bool,
    /// A parent asked for the available update now.
    pub requested: bool,
    /// What the hub last heard from this device's updater.
    pub reported: UpdateStatus,
}

/// The request the agent leaves for the updater: a parent's "update now" (which may
/// retry a failed release), or an automatic update of a newer release.
pub fn request_for(settings: &UpdateSettings, status: &UpdateStatus, idle: bool) -> UpdateRequest {
    let now =
        settings.requested && matches!(status.state, UpdateState::Available | UpdateState::Failed);
    let automatic = !now && settings.automatic && status.state == UpdateState::Available;
    UpdateRequest {
        apply: now || automatic,
        automatic,
        idle,
    }
}
