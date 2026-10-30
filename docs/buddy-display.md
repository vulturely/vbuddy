# Buddy screen

The optional screen shows an animated onion while idle, listening/speaking status, the wake word ("Say “hey buddy”"), and a short read-only conversation. Swipe left for a large clock with the date; swipe right (or use the page dots) to come back. Only gateway-accepted questions and authorized speech appear. Answers awaiting approval never appear. Live sessions show status without invented captions. Muting, stale settings, disconnects and 20 seconds of inactivity clear private conversation text.

Captions are a per-device parent setting (`ConfigureCaptions`), on by default. With captions off the screen shows status only (listening, waiting, speaking, muted, offline, live): no accepted questions, answers or spoken cues. Switching captions off clears text already on the screen. The same switch decides whether parents see the device's live captions.

The current host is Linux/Pi with a graphical desktop and Chromium. Devices without either stay headless. The Svelte/TypeScript view is portable; native Android/iOS screen hosts are not implemented.

## Screen controls

Besides Wi-Fi and the theme (below), the screen has three controls and nothing else that changes the Buddy:

- **Microphone.** "Mute microphone" turns listening off at once. "Turn listening on" undoes only a mute made at the screen. When a parent muted the Buddy from the app, the button reads "A grown-up paused listening" and is disabled; only a parent can turn it back on. While muted from either side, the Buddy neither listens nor sends live audio or video; approved answers still play.
- **Volume.** A slider from 0 to 100. The speaker amplifier has no mixer control, so the agent scales every sound it plays (answers, the family voice, local cues, live talk). Loudness follows the square of the level.
- **Camera.** A status pill: "Camera off", "Camera on" (a parent allowed the camera) or "A grown-up is watching" (a parent has the live view open, shown in red). While someone watches, a small framed preview shows the same picture they see. The camera never runs just for the screen, so there is no preview otherwise.

The screen mute and the volume are saved in `/var/lib/fambuddy-agent/screen.json` (the agent's systemd `StateDirectory`, mode 0700), so they survive restarts. Without a saved volume the Buddy plays at full volume.

The browser can only ask for these through the token-protected loopback server: `POST /api/control` accepts `{"action":"mute"}`, `{"action":"unmute"}`, `{"action":"volume","level":0-100}` or `{"action":"theme","theme":"light"|"dark"}`, and `POST /api/wifi` accepts `{"action":"wifi_scan"}` or `{"action":"wifi_join","ssid":…,"password":…|null,"pin":…}`, as JSON (at most 512 bytes), with the display token and this page's own `Origin`. The server forwards it over the display socket, which still accepts requests only from the configured display UID and serves the agent nothing else to change. `GET /api/preview` returns the current live-view JPEG (at most 256 KiB) or `204` when nobody is watching.

## Wi-Fi from the screen

The Wi-Fi button shows the network in use and whether the internet works ("Home · Online", "Home · No internet", or "No Wi-Fi"); the agent refreshes it every 5 seconds from NetworkManager (`nmcli`). Tapping it opens the Wi-Fi panel: nearby networks, an on-screen keyboard for the password, and a PIN pad.

Changing networks needs the **screen PIN** a parent sets in the FamBuddy app (4 to 8 digits). Without one, the panel only says to set it. The agent asks the hub to check the PIN before it touches NetworkManager; the hub keeps only a salted PBKDF2 hash and, after 5 wrong PINs in a row, refuses every try for 5 minutes; each further 5 wrong PINs without a correct one double the wait, up to a day. The password goes to `nmcli --ask` on standard input, never into process arguments, and is not stored by the screen or the agent (NetworkManager keeps it in its system connection, as for any saved network).

When the screen is set up and NetworkManager manages a Wi-Fi device (`nmcli` present, `NetworkManager.service` active, a Wi-Fi device that is not `unmanaged`), the installer writes `/etc/polkit-1/rules.d/50-fambuddy-agent-network.rules`, which lets only the `fambuddy-agent` user scan, add a system Wi-Fi connection and activate it. The screen account gets no network rights. Without NetworkManager the rule is not installed and Wi-Fi is changed with the system tools. To remove Wi-Fi changes from the screen, delete that file.

## Theme

"Dark theme" / "Light theme" switches the screen's colours. The choice is saved with the other screen preferences (`screen.json`), because the screen's browser profile is wiped at each start.

## Install

Release archives include the built screen; for a source build run `pnpm install --frozen-lockfile` and `pnpm display:build` first. The installer copies `target/device-display` to `/opt/fambuddy/display` when present. Upgrading an enabled display requires the bundle. The one-command installer turns the kiosk screen on only when a display is connected and the Pi has at least 1 GB RAM (see below); otherwise display support stays disabled. The steps below are for a Pi with a graphical desktop instead of the kiosk.

Choose a dedicated non-root desktop login separate from `fambuddy-agent` and `fambuddy-capture`. Add it to the IPC group with `sudo usermod -aG fambuddy-ipc <desktop-user>`, then log out/in. Find its UID with `id -u <desktop-user>`. Add `"display_enabled": true` and `"display_uid": <numeric-uid>` to the **existing** `/etc/fambuddy/agent.json`, preserving all other fields. Restart `fambuddy-agent.service`.

The agent creates `/run/fambuddy/display.sock`, mode 0660, restricted to the configured peer UID. An optional `display_socket` must remain separate from capture within the same private runtime directory. From the graphical desktop login:

```sh
cd /opt/fambuddy
/opt/fambuddy/bin/fambuddy-device display \
  --socket /run/fambuddy/display.sock --assets /opt/fambuddy/display
```

For optional desktop autostart, copy `/opt/fambuddy/display/fambuddy-display.desktop` into that login's `~/.config/autostart/`. Disable by removing that entry and setting `display_enabled` to `false`, then restarting the agent. The viewer gets no microphone access, approvals, gateway credentials or parent controls; its only controls are the screen mute, undoing that mute, the volume, the theme, and Wi-Fi (behind the screen PIN).

### Pi without a desktop (Raspberry Pi OS Lite)

A Lite install has no graphical session for Chromium to draw in, so the Buddy screen runs as a kiosk. The [one-command installer](platform-build-deploy.md#install-on-any-raspberry-pi) sets it up by itself when a display is connected (`/sys/class/drm/*/status`) and the Pi has at least 1 GB RAM; `--screen` / `--no-screen` override that. On an installed Buddy, `sudo /opt/fambuddy/bin/fambuddy-device screen --on` (or `--off`) does the same without upgrading; `scripts/install/setup-raspberry-pi-display.sh` is kept as a wrapper around it. The Rust device service (`application/services/deployment/screen.rs`):

- installs `cage`, `chromium` and a font. cage is a kiosk Wayland compositor: it shows one app full screen, with no desktop, taskbar or other apps, and the session ends when that app closes;
- creates a `buddyscreen` login with a locked password and no sudo, and adds it to `fambuddy-ipc`;
- sets `display_enabled` and `display_uid` in `/etc/fambuddy/agent.json`, keeping every other field (the installer does this inside the reviewed install/upgrade, so a failed upgrade rolls it back);
- auto-logs `buddyscreen` in on `tty1` (the HDMI console) through `/etc/systemd/system/getty@tty1.service.d/buddy-screen.conf`, and its `~/.bash_profile` runs the screen inside cage;
- when NetworkManager manages Wi-Fi, installs the agent's Wi-Fi rule (above);
- restarts `fambuddy-agent` and the `tty1` login.

To turn it off: `sudo /opt/fambuddy/bin/fambuddy-device screen --off` (or the installer with `--no-screen`). It removes the autologin drop-in, the kiosk profile and the Wi-Fi rule, sets `display_enabled` to `false`, and restarts the agent and `getty@tty1`. The `buddyscreen` account and packages stay, so turning it on again is quick.

## Privacy and verification

Conversation stays in bounded process memory: eight messages, at most 8,000 UTF-8 bytes each. The viewer uses a temporary private browser profile and token-protected loopback server. No transcript storage, browser microphone access, chat submission or gateway credentials are provided. Live-view frames are kept in agent memory only while a parent watches and are dropped when the view ends or the Buddy goes offline. Hidden tabs and connection errors clear text. A screen requires the same physical privacy as audible speech.

`pnpm display:dev` starts the UI; without the authenticated local API it shows offline. The Rust viewer's `--no-browser` option serves built assets for manual inspection without starting Chromium. Never expose this loopback service through a proxy.

`pnpm verify` includes strict TypeScript/Svelte checks, frontend tests with coverage and a production build. `pnpm verify:coverage` checks listed Rust files individually. Physical screen/audio/wake recognition and native mobile-host checks require hardware.
