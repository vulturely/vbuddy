# Signed updates

A Raspberry Pi Buddy can install new releases on its own, but only releases signed with the project's release key, only newer than what it runs, and only when a parent allows it and nobody is using the Buddy. An update pauses the Buddy for about one to three minutes, then listening, the capture light and the screen come back as they were. A failed update rolls back to the release that was running.

Automatic updates are **off** until a parent turns them on for a device. A parent can also press "Update now" when an update is available.

## What a parent sees and does

The hub keeps, per device (`DeviceSettings` in `gateway.proto`):

| Field | Meaning |
| --- | --- |
| `auto_update` | A parent turned automatic updates on (`ConfigureUpdates`). Off by default. |
| `installed_version` | The release the device runs, such as `v0.1.57`. Empty for a local build. |
| `available_version` | The newest release the device verified. |
| `update_state` | `CURRENT`, `AVAILABLE`, `INSTALLING` or `FAILED` (`UNSPECIFIED` until the device reports, and for local builds). |
| `update_requested` | A parent pressed "Update now" (`install_update`). Cleared once the device reports `INSTALLING`, `FAILED`, or runs the available release. |

"Update now" is refused unless a newer release is `AVAILABLE`, or a previous attempt `FAILED` and may be retried. With automatic updates on, the device installs a newer release whenever it is idle. Automatic updates do not retry a release that failed to install; "Update now" does.

Both commands are scoped to one device, including through the encrypted remote relay.

## How it works on the device

Three pieces, each with the least it needs:

- **Agent** (`fambuddy-agent`, sandboxed, localhost only). Every five seconds it reads the updater's status from `/run/fambuddy-updater/status.json` and sends it to the hub with `ReportVersions` when the hub has something else. It keeps `/run/fambuddy/update-request` saying whether the parent's settings call for an update (rewritten when that changes, and once at start so nothing an earlier run left behind counts), for example `{"apply":true,"automatic":false,"idle":true}`. The request cannot name a version or a download address. `idle` means nothing is being spoken, no live talk or view is open, no approved answer is waiting, and there was no wake word or question in the last minute.
- **Updater** (`fambuddy-updater.service`, root, one-shot). Runs `fambuddy-device update`. Started by `fambuddy-updater.timer` (15 minutes after boot, then every 6 hours, randomized by up to 30 minutes) and by `fambuddy-updater.path` whenever the agent changes its request.
- **Hub** stores the parent's choices and the device's reports; it never downloads or installs anything.

Each updater run first takes the upgrade lock. While an install or another update holds it (the timer can fire while `fambuddy-pi.sh` is still running), the run skips with `{"skipped": …}` and succeeds; the timer checks again later. Otherwise it:

1. Reads the latest release tag of the public `vulturely/vbuddy` repository from the GitHub API, then downloads that tag's `SHA256SUMS` and `SHA256SUMS.sig` over HTTPS (`curl`, HTTPS only, TLS 1.2+, size and time limits) into `/var/lib/fambuddy-updater/download` (root only).
2. Verifies the signature with the public key built into the binary, then compares the tag with `/opt/fambuddy/VERSION`. It writes the result to the status file. A network failure leaves the last status; a release that fails verification is reported `FAILED` and nothing is advertised.
3. Stops here unless the agent's request asks to install and policy allows it (a newer release; not a release that already failed, for an automatic update).
4. Downloads the archive, checks it against the signed checksum, unpacks it, checks every file against the archive's own `SHA256SUMS`, and checks that its `VERSION` is the verified tag. The release's own native Vosk/Piper libraries are installed with it (an older release without them reuses the installed ones); the installed voice models are reused.
5. Waits, up to six hours, until the agent's request says idle and the indicator (`/run/fambuddy/state`) is not `speaking`, `live-talk` or `live-view`. A withdrawn request ends the wait.
6. Reports `INSTALLING`, stops capture and the indicator if they run, and runs the reviewed upgrade (stage, swap, configuration, units, firewall, restart hub and agent, verify, roll back on failure). It then starts capture and the indicator again if they were running, and restarts the screen's login if the screen is set up.
7. Reports `CURRENT` with the new version, or `FAILED` after a rollback, and removes the downloads.

The legacy `fambuddy-device upgrade` command requires a parent's mute so nothing can listen during the swap. The updater, and the one-command installer (`fambuddy-pi.sh`), replace that one precondition: it stops the capture service (the only process with the microphone and camera) itself, the upgrade still refuses to run while capture or the indicator is active, and afterwards the agent must authenticate to the hub. Everything else in the upgrade is the same code.

What the updater does not do: install system packages, download models, change the parent origin or the trusted LAN, or touch keys, identity or the database. A release that needs any of those is installed by hand (see [Upgrade an existing Pi](platform-build-deploy.md#upgrade-an-existing-pi)).

## Trust model

- CI signs each release: Ed25519 over the bytes `vbuddy-release <tag>\n` followed by the release's `SHA256SUMS`. Binding the tag stops an old signed release being served as a newer one.
- The device has only the public key (`RELEASE_PUBLIC_KEY` in `crates/fambuddy-device/src/domain/update.rs`). It refuses a release when the signature does not verify for that exact tag, when the archive's SHA-256 is not the signed one, or when the tag is not newer than the installed one (no downgrades).
- Releases are published to the public repository `vulturely/vbuddy` (the source repository is private), with the same signed assets: CI uploads them there only after signing and publishing the private release. A device trusts the signature, not the repository.
- The GitHub API only names the latest tag. Downloads go to fixed `https://github.com/vulturely/vbuddy/releases/download/<tag>/...` addresses built from a tag that must look like `v1`…`v1.2.3.4`.
- The agent is less trusted than the updater. The most a misbehaving agent can do is ask for the newest signed release at a bad moment; it cannot pick an older or unsigned one.
- The placeholder key in the source is not a key: a build that still carries it refuses every update.
- A local build has no `VERSION`, so its installed version is unknown and it is never updated automatically. Install a published release once to start receiving updates.
- Files in the agent's directory are opened without following links, must be regular files and are size-limited. The updater writes only to root-owned directories, by atomic rename.

The one-command installer (`fambuddy-pi.sh`) carries the same public key (a test keeps them equal). Once the key is configured it verifies `SHA256SUMS.sig` for the exact tag and refuses an unsigned release; until then it checks `SHA256SUMS` only and says so. `SHA256SUMS` also lists `fambuddy-pi.sh`, so the signature covers the installer script. A local build (`--local`) is checked with `SHA256SUMS` only.

## Set up the release key (owner, once)

You need OpenSSL 3.

```sh
bash scripts/release/generate-signing-key.sh
```

It prints two things and writes nothing to the repository:

1. A private key (`-----BEGIN PRIVATE KEY-----` … `-----END PRIVATE KEY-----`). Store the whole block as the GitHub Actions repository secret **`VBUDDY_RELEASE_SIGNING_KEY`** (Settings → Secrets and variables → Actions). Keep an offline backup. Never commit it.
2. A line such as `pub const RELEASE_PUBLIC_KEY: &str = "…";`. Put it in `crates/fambuddy-device/src/domain/update.rs` in place of `pub const RELEASE_PUBLIC_KEY: &str = PLACEHOLDER_KEY;`, and release that change.

**Current key** (configured 2026-10-29): public key `2F811apTDprEuyl47sIoInjXoMdg0DclKpOWdAfDDxA=`, built into `RELEASE_PUBLIC_KEY` and `RELEASE_KEY`. The private key is the GitHub Actions secret `VBUDDY_RELEASE_SIGNING_KEY`, with the owner's backup of both halves in the Swavan Studio secret "vbuddy release signing key".

A device trusts the key only once it runs a release built with it. Devices on a placeholder build refuse every update, so install the first release built with the real key by hand (run the one-command installer again). Also put the same key in `RELEASE_KEY` in `scripts/install/fambuddy-pi.sh`; a test fails while they differ. Later releases then arrive signed.

From then on the CI publish step signs every release with `scripts/release/sign-sums.sh` and uploads `SHA256SUMS.sig` next to the archive. If the secret is missing, the publish step fails before it creates a tag or a release; it never publishes an unsigned release. Release tags must be numeric (`v0.1.57`; at most four parts) or the signing step refuses them, because devices could not install them.

## Rotate the key

1. Generate a new key pair as above, but keep the old secret for now.
2. Put the new public key in `update.rs`, and publish one release signed with the **old** key. Devices accept it (old key) and from then on trust only the new key.
3. Once your devices run that release, replace the `VBUDDY_RELEASE_SIGNING_KEY` secret with the new private key. Later releases are signed with it.

A device that missed the transition release refuses releases signed with the new key; upgrade it by hand. If the private key leaks, ship a release with a new public key as soon as possible and upgrade devices that cannot receive it by hand.

## Turn automatic updates off

- Per device: the parent app's switch (`ConfigureUpdates` with `automatic: false`). This is the default.
- On the device, for everything including "Update now": `sudo systemctl disable --now fambuddy-updater.timer fambuddy-updater.path`. The device then reports nothing new; turn them back on with `enable --now`.

## Roll back

A failed update rolls back by itself to the previous application, configuration and units, and the state shows `FAILED`. Each update also leaves a private backup in `/var/backups/fambuddy/<id>/` (the previous `/opt/fambuddy` is in `application/`).

To go back to an older release by hand, use the reviewed upgrade with that release's tag (the manual path does not apply the no-downgrade rule):

```sh
sudo systemctl disable --now fambuddy-updater.timer fambuddy-updater.path
curl -fsSL https://github.com/vulturely/vbuddy/releases/latest/download/fambuddy-pi.sh \
  | sudo bash -s -- --version v0.1.56
```

Keep automatic updates off while you run an older release, or the device moves to the newest one again. The upgrade re-enables the updater units, so disable them again afterwards if needed.

## Logs and checks

```sh
systemctl list-timers fambuddy-updater.timer
journalctl -u fambuddy-updater.service
cat /run/fambuddy-updater/status.json
sudo /opt/fambuddy/bin/fambuddy-device update --check-only
```

`update --check-only` checks and writes the status without installing anything.
