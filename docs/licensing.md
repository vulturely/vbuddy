# FamBuddy licenses

FamBuddy licenses come from the owner's Swavan App Platform (SAP). Only paid features need one. Voice, captions, the Buddy screen, Wi-Fi, updates, approvals on the home network, audio-only live talk and everything else keep working without a license, and never depend on one.

## Paid features

| Feature id | What it turns on |
| --- | --- |
| `fambuddy.on_device_ai` | [On-device AI](local-ai.md): the hub asks the FamBuddy's own model only while the license includes it (checked when routing and again before asking, with `Hub::licensed`). Without it the device behaves as if it had no on-device AI. |
| `fambuddy.remote_access` | Away-from-home access through the family server relay: new relay setups (`pair-relay`, setup acceptance), `EnableRemote`, and serving existing remote channels. |
| `fambuddy.server_alerts` | Approval notices to the family server (`NotifyApproval`). Also needs remote access, since notices go through the device's remote channel. |
| `fambuddy.live_camera` | Live camera: `ConfigureCamera` with `enabled: true` and video in live talk. Audio-only live talk stays free. |

A refused paid feature fails with `FAILED_PRECONDITION` and a message such as "This needs a FamBuddy license with Live camera."

When a license expires or is removed, its features turn off straight away:

- The camera reads as off in `DeviceSettings` and a running video talk ends. The parent's camera choice is kept and comes back with a license.
- Remote channels stop being served (no commands, snapshots or media). They are kept, not deleted, and serve again once the device has a license with remote access.
- No more approval notices go to the family server.

## Installing a license (parents)

1. Get the device's license from Swavan (a `.swavan-license` file; its contents are one line of text).
2. In the FamBuddy app, send `InstallLicense { device, token }` with that text. Surrounding spaces and line breaks are ignored.
3. The hub checks it before storing it: it must be signed by SAP's FamBuddy key, be for the audience `fambuddy`, and not be expired or not yet valid. Otherwise it is refused with "That is not a valid FamBuddy license…" or "That FamBuddy license has expired…" and nothing changes.
4. An empty token removes the license.

A license is installed per device. A family with two Buddies installs a license on each. Install it on the home network; while a device has no remote access, the relay does not serve it. A license can be renewed from away while remote access is still licensed.

The token stays on the hub in encrypted SQLCipher storage (`devices.license`). No output ever includes it. Parents and the device see only `DeviceSettings.license`:

- `state`: `NONE` (no license, or one this hub cannot trust), `VALID` or `EXPIRED`.
- `edition`: the edition SAP issued, for example `family`.
- `features`: the FamBuddy feature ids it grants. Empty unless `VALID`. Unknown ids are not listed.
- `expires_at`: RFC 3339, empty for a license without an end.

## Offline behaviour and expiry

The hub verifies licenses offline. It never contacts SAP. The state is worked out again every time it is used, from the stored token and the hub's clock. A license whose `exp` has passed reads as `EXPIRED` and its features turn off without anyone doing anything. A newer license (for example SAP's renewal) is installed the same way and replaces the old one.

The hub refuses licenses bound to a device key or a seat (SAP's `device_public_key` or `seat` claims), because it cannot prove it holds that key. Issue FamBuddy licenses without a device binding. Revocation lists are not imported. Use short expiry and renewal instead.

## The SAP key

The hub trusts one key, `SAP_FAMBUDDY_PUBLIC_KEY`, in `crates/fambuddy/src/domain/license.rs` (plus a development key in local builds only; see below).

**Current key** (configured 2026-10-29): `8WNcEYHndhOHtwoiE4ge1bQG9mgo+SM7aYXx6SEoAj4=`. This is the Ed25519 public key (32 bytes, standard base64) of the SAP application "FamBuddy", audience `fambuddy`. The private key stays encrypted in SAP and never reaches vbuddy.

SAP signs licenses with the application's id as the JWS key id (`kid`). The hub reads that id only to find the key. Trust comes from the pinned public key alone, so the application id does not need to be configured here.

To rotate the key, paste the new public key into `SAP_FAMBUDDY_PUBLIC_KEY` and release that change. Licenses signed with the old key then read as `NONE`, so reissue them from SAP before the release. Tests never use this key: they sign with their own test key, which the hub accepts only in tests (`Hub::with_license_authority`, `#[cfg(test)]`).

### Development licenses (local builds only)

A development SAP has its own FamBuddy application and key, so its licenses read as `NONE` on a normal hub. To test licensed features against a development SAP, build the Pi archive with that application's public key:

```sh
VBUDDY_DEV_LICENSE_KEY='<development SAP FamBuddy public key>' bash scripts/build/build-raspberry-pi.sh
```

- The hub then also trusts that key (`DEVELOPMENT_PUBLIC_KEY`, compiled in from `FAMBUDDY_DEV_LICENSE_KEY`). The pinned SAP key is still tried first.
- Licenses the development key signed show `development: true` in `DeviceSettings.license`, and the FamBuddy app labels them **Development license**.
- A release never trusts a development key. `build-raspberry-pi.sh` refuses `VBUDDY_DEV_LICENSE_KEY` together with `VBUDDY_RELEASE_VERSION`, and the hub's `build.rs` refuses `FAMBUDDY_DEV_LICENSE_KEY` together with `FAMBUDDY_RELEASE_VERSION`. CI builds set neither key, so signed releases trust the pinned key alone.
- `BUILD-INFO.txt` in the archive records `development_license_key=yes` or `no`.
- The key must be a base64 Ed25519 public key (44 characters ending in `=`), or the build stops.

The verifier is the vendored, unmodified SAP crate `vendor/swavan-license-protocol`. See `vendor/README.md` for its source commit.

## Setting up SAP (owner)

1. In SAP, register an application named **FamBuddy** with the stable license audience `fambuddy`. The audience cannot be changed later.
2. Add the feature catalog: `fambuddy.on_device_ai`, `fambuddy.remote_access`, `fambuddy.server_alerts` and `fambuddy.live_camera`.
3. Copy the application's public key into `SAP_FAMBUDDY_PUBLIC_KEY`, as described above. This is done for the current key.
4. Issue offline licenses (**Issue offline application license**): choose an edition, select the features that family paid for, set an expiry, and do not attach an activation request (no device binding). The user downloads the `.swavan-license` file and a parent installs it as above.
5. Renew before expiry. Renewal keeps the edition and features, and the new file is installed the same way.
