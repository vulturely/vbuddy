# Build and deploy Buddy

## What you can deploy today

| Platform                                                         | Build output                                                                     | Deployment support                                                              |
| ---------------------------------------------------------------- | -------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| Raspberry Pi 3/4/5/400/Zero 2 W with 64-bit Raspberry Pi OS Bookworm or newer | ARM64 Linux hub/device binaries, native speech libraries, optional screen, units and the one-command installer | Native systemd installation and upgrade with one command |
| Android ARM64                                                    | Portable Rust `.rlib` libraries                                                  | Native Android host, FFI/JNI, permissions and APK packaging are not implemented |
| iPhone/iPad ARM64                                                | Portable Rust `.rlib` libraries                                                  | Native iOS host, FFI, permissions and Xcode app/signing are not implemented     |

The Pi archive targets `aarch64-unknown-linux-gnu`, ARMv8, and glibc 2.36 or newer. Check `uname -m` on the Pi: it must print `aarch64`. This archive does not support 32-bit Pi OS, Pi Zero/Zero W/1, Pi 2 v1.1, or older Bullseye userspaces; the installer explains which applies. Bookworm and newer 64-bit Pi OS are the intended baseline; Lite works, and the installer sets up the optional screen as a kiosk (no desktop needed).

## Install on any Raspberry Pi

One command installs FamBuddy, or upgrades the FamBuddy already on the Pi. Run it on the Pi (over SSH or at its keyboard):

```sh
curl -fsSL https://github.com/vulturely/vbuddy/releases/latest/download/fambuddy-pi.sh | sudo bash
```

A new install pairs with Swavan's parent app at `https://vulture.swavan.com`; the installer says so as it goes. To use your own parent app instead, name it:

```sh
curl -fsSL https://github.com/vulturely/vbuddy/releases/latest/download/fambuddy-pi.sh \
  | sudo bash -s -- --app-origin "<PARENT_APP_ORIGIN>"
```

To upgrade, run the same command without any option (no need to mute Buddy or stop capture: the upgrade stops capture and the indicator itself and starts them again afterwards). An upgrade keeps the parent app, trusted networks and every other installed setting; the default never replaces one.

`fambuddy-pi.sh` (`scripts/install/fambuddy-pi.sh`, published with every release and listed in its signed `SHA256SUMS`) only checks that the Pi can run FamBuddy, downloads and verifies the release, installs the system packages (`bootstrap-system.sh`) and hands over to the Rust installer, `fambuddy-device install-system --auto`. Rust decides the rest:

- **Install or upgrade.** An existing identity in `/etc/fambuddy` means upgrade (the reviewed upgrade: capture and the indicator stopped for the swap, backup, swap, verify, roll back on failure, then capture restored); otherwise a fresh, muted installation.
- **Hardware.** It reads the board model (`/proc/device-tree/model`), memory (the board revision code in `/proc/cpuinfo`, else `/proc/meminfo`), sound cards (`aplay -l`, `arecord -l`), cameras (`v4l2-ctl`, and `rpicam-hello --list-cameras` for ribbon cameras), connected displays (`/sys/class/drm/*/status`) and whether NetworkManager runs and manages Wi-Fi, then chooses:
  - **speaker**: an I2S amplifier/DAC (HAT, MAX98357A, HiFiBerry, ...), else USB audio, else HDMI audio when a screen is connected, else the headphone jack. The ALSA name uses the card id (`plughw:CARD=MAX98357A,DEV=0`), so it survives card renumbering;
  - **microphone**: the first capture card (USB microphone or array, voice HAT). It goes into `/etc/fambuddy/capture.json` with the camera; capture itself stays off until the administrator runs the installer with `--enable-listening` ([runbook](fambuddy-pi-security.md));
  - **camera**: the first USB (UVC) webcam node that can capture video. A ribbon (libcamera) camera is reported but stays off: the Buddy camera reads `/dev/videoN` with FFmpeg. No camera, no camera features;
  - **screen**: the kiosk from [Buddy screen](buddy-display.md) (cage, the `buddyscreen` login on tty1) only when a display is connected **and** the Pi has at least 1 GB RAM; 512 MB boards stay voice-only so speech recognition keeps its memory;
  - **Wi-Fi from the screen**: the agent's NetworkManager rule only when the screen is on and NetworkManager manages a Wi-Fi device;
  - **on-device AI**: `"local_ai": true` in `agent.json` with 4 GB RAM or more. Then, when the release carries the llama.cpp server, it downloads the checksum-pinned model into `/var/lib/fambuddy-ai/models` (before any downtime; a model that does not verify is never kept, and the install goes on without on-device AI), installs the hardened `fambuddy-ai.service` with the server build for this CPU, points the hub at it and starts it ([On-device AI](local-ai.md)). Smaller Pis never download the model;
  - **sound device rules**: the unit files allow no sound device; drop-ins (`fambuddy-agent.service.d/audio.conf`, `fambuddy-capture.service.d/audio.conf`) allow only the chosen speaker card's playback PCM and the microphone card's capture PCM, each with that card's control node. Every install and upgrade (the signed updater too) rewrites them from the configured devices and the current `aplay -l` / `arecord -l` card numbers; `default` or a card no longer present means the lowest-numbered card, as ALSA's default does;
- **Summary.** It prints the model, memory, and what is on or off and why.

On upgrade every installed setting in `agent.json` and `capture.json` is kept; only missing ones are added. When the screen is on, the upgrade restarts its login so the screen runs the new viewer and screen app. The hardware the settings were chosen for is recorded in `agent.json` (`"hardware"`); when it differs, the summary says so and suggests `--redetect`. The installed voice model is reused when it verifies.

### Support matrix

| Board | Runs FamBuddy | What it gets |
| --- | --- | --- |
| Pi 5 (4 GB, 8 GB, 16 GB) | Yes | Everything the hardware has: speaker, microphone, USB camera, screen with Wi-Fi from the screen, on-device AI allowed |
| Pi 5 (1 GB, 2 GB), Pi 4 / Pi 400 (2 GB), Compute Module 4/5 | Yes | As above, except on-device AI (needs 4 GB) |
| Pi 4 / Pi 400 (4 GB, 8 GB) | Yes | Everything the hardware has, on-device AI allowed |
| Pi 4 (1 GB), Pi 3 B/B+, Pi 2 v1.2, Compute Module 3 | Yes | Voice, camera; screen when connected (1 GB); no on-device AI |
| Pi Zero 2 W, Pi 3 A+ (512 MB) | Yes | Voice and camera only: no screen even with one attached (512 MB), no on-device AI |
| Pi 1, Pi 2 v1.1, Pi Zero, Zero W, Compute Module 1 | No | 32-bit-only processors (ARMv6/ARMv7): the installer stops with "cannot run FamBuddy" |
| Any capable Pi on 32-bit Raspberry Pi OS | Not as installed | The installer stops and asks you to reinstall Raspberry Pi OS (64-bit) |
| Raspberry Pi OS Bullseye or older (glibc < 2.36) | No | The installer asks for Bookworm or newer |

Recorded hardware from a Pi 5 (4 GB, MAX98357A amplifier, C920 webcam, HDMI), a Pi 4 (2 GB, USB speakerphone, no display), a Pi 3 B+ (1 GB, HDMI audio only) and a Pi Zero 2 W (512 MB, ReSpeaker 2-mic HAT) is in `crates/fambuddy-device/tests/fixtures/hardware`; `tests/hardware.rs`, `tests/deployment/auto.rs` and `tests/pi_installer.rs` check these decisions and the refusals. Real audio, camera and screen behaviour still needs each physical board.

### Options and exit codes

| Option | Meaning |
| --- | --- |
| `--app-origin URL` | Your parent app's HTTPS origin. A new install without one pairs with Swavan's app at `https://vulture.swavan.com`; on upgrade it replaces the installed one, and leaving it out keeps that. |
| `--version vX.Y.Z` | Install that release instead of the latest. |
| `--local DIR` | Install a local build: `DIR` holds `vbuddy-raspberry-pi-aarch64.tar.gz` and `SHA256SUMS` (the output of `build-raspberry-pi.sh`). |
| `--screen` / `--no-screen` | Turn the screen on or off instead of detecting it (also on upgrade). `--screen` overrides the 1 GB rule. |
| `--redetect` | On upgrade, choose speaker, microphone, camera, screen and on-device AI again from the hardware. |
| `--enable-listening` | Turn on the microphone service (`fambuddy-capture`, which hears the wake word and questions and owns the camera) and its light (`fambuddy-indicator`), now and at boot. Needs a configured microphone. Buddy still listens only while a parent has listening on in the app. |
| `--disable-listening` | Turn both off, now and at boot. |
| `--role sibling` | Install a [Sibling](#install-a-sibling) (a headless Buddy: the hub and on-device AI only) instead of a Buddy. `--role buddy` is the default; any other value is refused. On upgrade the installed role is kept, and a different `--role` is refused. |
| `--interface NAME` | The network to use when several are connected (new installs). Advanced: `--address`, `--lan`, `--hostname`, `--relay-origin`, `--turn-url`, `--camera-device`. |

Exit codes: `2` wrong usage, `3` this Pi or OS cannot run FamBuddy (with the reason), `4` OS older than Bookworm, `5` not run as root, `6` missing tools or less than 2 GB free in the staging directory or `/opt`, `7` download or verification failed; others come from the Rust installer, whose message says what to do.

Downloads are checked against `SHA256SUMS`. Once the release key is configured (see [Signed updates](updates.md)), the script also verifies `SHA256SUMS.sig` for the exact tag with that key and refuses an unsigned release; until then it says it checked SHA-256 only.

A release that carries an incomplete native speech bundle is refused with exit code `7` before any package is installed or model downloaded, naming the missing file; `install-system --auto` checks the same thing before it downloads anything, so a bad download costs no apt work and no downtime. A release carrying no bundle at all is an older one: an upgrade may keep the installed libraries, while a fresh install insists on them.

### What Raspberry Pi OS owns

FamBuddy installs into `/opt/fambuddy`, `/etc/fambuddy` and `/var/lib/fambuddy` and owns only its own services. The kernel, the Pi firmware (`raspi-firmware`, `rpi-eeprom`) and `/boot/firmware/config.txt` stay the administrator's: no install, upgrade or signed update replaces them, and none reboots the Pi. Keeping Raspberry Pi OS patched is the administrator's job, as is any device configuration an attached HAT needs there (I2S audio overlays, `camera_auto_detect`, display settings). The installer reads that hardware and configures FamBuddy for it, and never enables capture: the microphone service goes on only with `--enable-listening`, and only while a parent allows listening in the app. Supported boards are in the [support matrix](#support-matrix); the kiosk runtime (cage, Chromium and the Mesa/DRM drivers Pi OS provides) is installed with the screen, not by `bootstrap-system.sh`, so a Sibling and a voice-only Buddy never carry a browser.

### Install a Sibling

A **Sibling** is a headless Buddy: the same hub (`fambuddy-hub`) and the on-device AI model server only, for a stronger Pi (4 GB or more) that helps the family's Buddies. It has no microphone, speaker, camera or screen. It uses the same `fambuddy.on_device_ai` license as a Buddy's on-device AI. The design is in `docs/buddy-mesh.md` (phase 1). Install it with the same one command and `--role sibling` (the script passes the option to the Rust installer):

```sh
curl -fsSL https://github.com/vulturely/vbuddy/releases/latest/download/fambuddy-pi.sh \
  | sudo bash -s -- --app-origin "<PARENT_APP_ORIGIN>" --role sibling
```

From an unpacked release directory (after its `bootstrap-system.sh`), `sudo target/release/fambuddy-device install-system --repo . --role sibling --app-origin <PARENT_APP_ORIGIN>` installs a Sibling the manual way, with the same checks.

- **Needs on-device AI.** The installer refuses before it installs anything unless the hardware allows on-device AI ("A Sibling needs on-device AI: a 64-bit device with at least 4 GB of memory; this one has 2 GB."), the release carries the llama.cpp server, and the pinned model downloads and verifies.
- **What it installs.** `fambuddy-firewall.service`, `fambuddy-hub.service` (with its provider-hosts drop-in) and `fambuddy-ai.service` with its drop-ins, all enabled at boot. `/etc/fambuddy/hub.env` gets `FAMBUDDY_ROLE=sibling`; the hub reads it and refuses voice, screen and camera commands. A Buddy's `hub.env` has no `FAMBUDDY_ROLE` line, which the hub reads as `buddy`.
- **What it does not install.** No `fambuddy-agent`, `fambuddy-capture` or `fambuddy-indicator` service, no screen (kiosk login, cage, Chromium, Wi-Fi rule), no sound or camera drop-ins, no `capture.json`, no offline text reader, no speech recognition models and no signed updater. (The Piper voice model is still staged with the application, because the release layout and its checks are shared; nothing uses it.) `--screen` and `--enable-listening` are refused.
- **Network and sandbox.** The firewall rules are the same as a Buddy's; nothing new is opened. The hub and AI service units are unchanged.
- **Upgrades.** The signed updater is driven by the agent, which a Sibling does not have, so in phase 1 a Sibling is upgraded by running the installer again (with or without `--role sibling`). The upgrade reads the role from `hub.env` and keeps it: it stops and restarts only the hub, checks the hub's TLS, app origin and network isolation (there is no agent to authenticate or mute), and installs no agent, capture, screen, sound or updater units; `fambuddy-device verify-installed` likewise needs no mute. Changing the role needs a fresh install: `--role buddy` on a Sibling, or `--role sibling` on a Buddy, is refused.

### Redetect hardware

After changing the speaker, microphone, camera or screen, or moving the card to another Pi, mute Buddy and run:

```sh
curl -fsSL https://github.com/vulturely/vbuddy/releases/latest/download/fambuddy-pi.sh | sudo bash -s -- --redetect
```

To only turn the screen on or off on an installed Buddy, without upgrading: `sudo /opt/fambuddy/bin/fambuddy-device screen --on` (or `--off`).

### Uninstall

There is no automatic uninstall, because it deletes the family's encrypted database and the device identity. Back up `/etc/fambuddy` and `/var/lib/fambuddy` first if you may want them, then:

```sh
sudo systemctl disable --now fambuddy-updater.timer fambuddy-updater.path \
  fambuddy-capture.service fambuddy-indicator.service fambuddy-ai.service \
  fambuddy-agent.service fambuddy-hub.service fambuddy-firewall.service 2>/dev/null || true
sudo rm -f /etc/systemd/system/fambuddy-*.service /etc/systemd/system/fambuddy-updater.* \
  /etc/systemd/system/getty@tty1.service.d/buddy-screen.conf \
  /etc/polkit-1/rules.d/50-fambuddy-agent-network.rules
sudo rm -rf /etc/systemd/system/fambuddy-*.service.d
sudo nft delete table inet fambuddy 2>/dev/null || true
sudo rm -rf /opt/fambuddy /etc/fambuddy /var/lib/fambuddy /var/lib/fambuddy-agent \
  /var/lib/fambuddy-updater /var/lib/fambuddy-ai /var/backups/fambuddy
sudo userdel -r buddyscreen 2>/dev/null || true
for account in fambuddy-hub fambuddy-agent fambuddy-capture; do sudo userdel "$account"; done
sudo groupdel fambuddy-ipc
sudo systemctl daemon-reload
sudo systemctl restart getty@tty1.service
```

The system packages the installer added (ALSA tools, FFmpeg, cage, Chromium, ...) stay; remove them with `apt` if nothing else uses them.

## Build the Pi archive with Docker

Install Docker Engine/Desktop and Buildx. Docker builds run as the local Docker user; the engine must be accessible without an interactive sudo prompt. On standalone x86 Linux, enable ARM64 emulation for the smoke-test stage:

```sh
docker run --privileged --rm tonistiigi/binfmt --install arm64
docker buildx create --name buddy-builder --driver docker-container --use --bootstrap
```

Docker Desktop already provides multi-platform emulation. An ARM64 Docker host can execute the smoke checks natively. From a source checkout:

```sh
git clone https://github.com/swavan/vbuddy.git
cd vbuddy
bash scripts/build/build-raspberry-pi.sh
# Or, with pnpm installed: pnpm build:pi
```

Outputs:

```text
target/raspberry-pi/vbuddy-raspberry-pi-aarch64.tar.gz
target/raspberry-pi/fambuddy-pi.sh
target/raspberry-pi/SHA256SUMS
```

The builder uses pinned official Rust 1.98.1/Node/Debian images and `Cargo.lock`/`pnpm-lock.yaml`. Rust compilation uses the builder's CPU plus the GNU ARM64 cross-toolchain. The native speech bundle (Piper, Vosk) and the final smoke stage run as ARM64, emulated on an x86 builder, which makes the first build slow; Docker caches the native stage afterwards. The build verifies both ELF machine headers, loads the device executable on ARM64 Bookworm and checks linked libraries. It exports a deployment archive rather than a container to run on the Pi.

If the Docker host's default bridge network is broken (builds fail with `adding interface ... to bridge docker0 failed`), set `VBUDDY_BUILD_NETWORK=host` to build with host networking.

`.dockerignore` sends the build only the paths the image copies, so a new file at the repository root stays invisible to it until someone allowlists it. `bash scripts/build/check-build-context.sh` (or `pnpm check:context`) exports that context in a couple of seconds and names anything the Dockerfile copies that the context or the repository lacks. CI runs it in the fast job, so such a gap fails there instead of in the ARM64 build half an hour later.

The archive contains `target/release/fambuddy-hub`, `target/release/fambuddy-device`, the on-device AI server builds (`target/native/libexec/llama-server` and `llama-server-dotprod`, llama.cpp `v0.8.0` from its checksum-verified source, with its license), built screen assets, deployment scripts/units, documentation, dependency lockfile, `BUILD-INFO.txt`, `BUILD-TOOLCHAIN.txt` and an internal `SHA256SUMS`. It also carries the reviewed native speech bundle in `target/native` (`lib/libpiper.so`, `lib/libvosk.so`, ONNX Runtime, `share/espeak-ng-data`, and in `share/licenses` the Piper, Vosk, espeak-ng and ONNX Runtime notices beside `speech-SOURCES.md`, which records the exact upstream revision each of those binaries was built from), so a Pi needs no separate native step. Build information records source revision and whether the source tree was dirty. Models and credentials are not included; the installer downloads the checksum-pinned models.

## Native speech bundle

Release archives include this bundle (the `native` stage of `devices/fambuddy/raspberry-pi/build/Dockerfile`). You need the steps below only for a source build on the Pi or to inspect the bundle. It holds reviewed ARM64 Linux builds of the [Vosk C API](https://github.com/alphacep/vosk-api/blob/master/src/vosk_api.h), [Piper C API](https://github.com/OHF-Voice/piper1-gpl/blob/main/libpiper/include/piper.h), their shared-library dependencies, phonemizer data and required license/source notices:

```text
target/native/
  lib/libvosk.so
  lib/libpiper.so
  lib/<required ARM64 shared libraries>
  share/espeak-ng-data/<phonemizer data>
  share/licenses/<piper, vosk, espeak-ng and ONNX Runtime notices>
  share/licenses/speech-SOURCES.md
```

espeak-ng is linked into `libpiper.so` and ONNX Runtime ships beside it, so a release redistributes both under their own terms. The `native` stage copies their notices into `share/licenses` and writes `speech-SOURCES.md` from the build itself: the Piper, espeak-ng, ONNX Runtime and Vosk revisions it actually used, which is where a request for the corresponding source of a GPL component is answered from. Nothing there is hand-maintained, so the record cannot drift from the binaries.

Use the ABI expected by this repository's Rust adapters; an arbitrary Piper executable or interpreter wheel is not a replacement for `libpiper.so`. See [native prerequisites and security](fambuddy-pi-security.md). The installer stages this tree with the binaries and checks required assets before provisioning or downtime; the signed updater uses the bundle inside each release (an older release without one reuses the installed libraries).

### Build that SDK with Docker

`bash scripts/build/build-native-sdk.sh` builds only that `native` stage (the same pinned steps as the section below, in an ARM64 Debian Bookworm container), so the Pi does not compile anything. It fails if `ldd` reports a missing library. The bundle lands in `target/native-sdk`; copy it into a source build's `target/native`. `VBUDDY_BUILD_NETWORK=host` works here too.

### Prepare that SDK on the Pi

Use a separate source workspace on the ARM64 Pi. The following follows the upstream C/C++ build, pins Piper to the header reviewed against the Rust binding, and uses CMake 4.4.5 because Bookworm's packaged CMake is older than Piper's required 3.26. These native SDK builds and real speech quality still require validation on your Pi; the Rust Docker job does not build or certify them.

```sh
sudo apt-get update
sudo apt-get install -y build-essential git curl ca-certificates unzip pkg-config
mkdir -p ~/vbuddy-native-build
cd ~/vbuddy-native-build
curl -fL https://github.com/Kitware/CMake/releases/download/v4.4.5/cmake-4.4.5-linux-aarch64.tar.gz -o cmake.tar.gz
printf '%s  %s\n' 301d5063ab259577c1b57ce5490b1aab9ea5c56dc4c822f73499553dab94925f cmake.tar.gz | sha256sum --check
tar -xzf cmake.tar.gz
cmake_bin="$PWD/cmake-4.4.5-linux-aarch64/bin/cmake"

git init piper-source
git -C piper-source remote add origin https://github.com/OHF-Voice/piper1-gpl.git
git -C piper-source fetch --depth 1 origin 74ac24e7e8e2e57a5e1fada5505c74e3d9c1843a
git -C piper-source checkout --detach FETCH_HEAD
"$cmake_bin" -S piper-source/libpiper -B piper-build \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$PWD/native" -DCMAKE_INSTALL_LIBDIR=lib
"$cmake_bin" --build piper-build --config Release --parallel 2
"$cmake_bin" --install piper-build --config Release

curl -fL https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-linux-aarch64-0.3.45.zip -o vosk.zip
printf '%s  %s\n' 45e95d37755deb07568e79497d7feba8c03aee5a9e071df29961aa023fd94541 vosk.zip | sha256sum --check
unzip vosk.zip
cp vosk-linux-aarch64-0.3.45/libvosk.so native/lib/
mkdir -p native/share/licenses
cp piper-source/COPYING native/share/licenses/piper-COPYING
curl -fL https://raw.githubusercontent.com/alphacep/vosk-api/v0.3.45/COPYING -o native/share/licenses/vosk-COPYING
# espeak-ng is linked into libpiper.so and ONNX Runtime ships beside it: keep both
# notices with anything you redistribute, as the Docker build does.
for notice in COPYING COPYING.APACHE COPYING.BSD2 COPYING.UCD; do
  cp "piper-build/espeak_ng/src/espeak_ng_external/$notice" "native/share/licenses/espeak-ng-$notice"
done
onnx=$(echo piper-source/libpiper/lib/onnxruntime-linux-aarch64-*)
cp "$onnx/LICENSE" native/share/licenses/onnxruntime-LICENSE
cp "$onnx/ThirdPartyNotices.txt" native/share/licenses/onnxruntime-ThirdPartyNotices.txt
LD_LIBRARY_PATH="$PWD/native/lib" ldd native/lib/libpiper.so native/lib/libvosk.so
# From your source checkout on the Pi:
mkdir -p <SOURCE_CHECKOUT>/target/native
cp -a native/. <SOURCE_CHECKOUT>/target/native/
```

The Piper build downloads/builds its pinned phonemizer and downloads ONNX Runtime, then installs shared libraries and `share/espeak-ng-data`. Resolve any `ldd` “not found” entries before installing Buddy. Keep upstream source/build provenance and all dependency license/source notices with redistributed device images. References: [pinned Piper build instructions](https://github.com/OHF-Voice/piper1-gpl/blob/74ac24e7e8e2e57a5e1fada5505c74e3d9c1843a/libpiper/README.md), [Vosk release](https://github.com/alphacep/vosk-api/releases/tag/v0.3.45), [official CMake release/checksums](https://github.com/Kitware/CMake/releases/tag/v4.4.5).

## Install from a terminal with curl

Use the one command in [Install on any Raspberry Pi](#install-on-any-raspberry-pi). The installer selects an active private Ethernet/Wi-Fi LAN using the local routing table and interface addresses, then uses the Pi’s actual hostname with `.local`; no IP address or subnet is required. If several LANs qualify, it prompts through `/dev/tty`, including when invoked through curl. For unattended installs, select a network using `--interface eth0` (use your interface name). If no usable LAN exists, installation stops with an actionable error. Advanced `--address`, `--lan` and `--hostname` overrides remain available. Ensure mDNS resolves the device hostname; a DHCP reservation is useful when clients connect by numeric IP because upgrades preserve existing TLS identity.

Add `--version v0.2.0` to choose a specific release; the script itself is also published per release (`https://github.com/vulturely/vbuddy/releases/download/v0.2.0/fambuddy-pi.sh`). Download and inspect the script before executing it if you need to review the installer locally. Unattended updates after installation are signed; see [Signed updates](updates.md).

The bootstrap requires Bash, curl, tar, coreutils and a root session on 64-bit glibc Linux. It downloads the release archive and checksums, verifies the archive and its contents, runs the reviewed native prerequisite script and runs the Rust installer, which downloads the pinned voice/ASR models (an upgrade reuses the installed voice) and owns identity, private files, firewall, units, hardware settings and configuration. Downloads need Internet access and enough space for the archive, models and staged installation.

The earlier entry point still works and now runs `fambuddy-pi.sh`: `install-raspberry-pi.sh install|upgrade latest|vX|DIR [native-bundle] [options]`. The mode is detected rather than taken from the first argument, and the native-bundle argument is ignored because releases carry the libraries.

Fresh installation refuses existing or partially initialized identity. Core services (firewall, hub, agent) start muted on a fresh install and are enabled at boot, so the Buddy comes back after a reboot or power cut with the listening setting a parent last chose (and the listener service only if it was enabled with `--enable-listening`); an upgrade enables them too; microphone/camera capture remains off. Pair and authorize through the parent app, review the physical indicator and device permissions, then explicitly enable capture: run the same one command with `--enable-listening` (see the [security runbook](fambuddy-pi-security.md)). The screen is set up when the hardware supports it; see [Buddy screen](buddy-display.md).

While muted, check the installed system and native synthesis without opening audio hardware:

```sh
sudo /opt/fambuddy/bin/fambuddy-device verify-installed
sudo env LD_LIBRARY_PATH=/opt/fambuddy/lib \
  /opt/fambuddy/bin/fambuddy-device benchmark-voice --models /opt/fambuddy/models
```

Systemd units already set the native library search path; direct diagnostic commands need it explicitly.

### Optional capture and indicator services

After pairing, voice enrollment and parent permission, review the capture/indicator unit templates and adapt hardware paths for your Pi. Docker releases retain these templates under `/opt/fambuddy/share/fambuddy/units` after installation. Install and start the reviewed units explicitly:

```sh
sudo install -m 0644 /opt/fambuddy/share/fambuddy/units/fambuddy-capture.service /etc/systemd/system/
sudo install -m 0644 /opt/fambuddy/share/fambuddy/units/fambuddy-indicator.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl start fambuddy-indicator.service fambuddy-capture.service
```

For source builds, the originals are in `devices/fambuddy/linux/systemd/` and `devices/fambuddy/raspberry-pi/`. Parent mute/consent remains authoritative. Enable boot startup only after device testing. The installer already wrote the detected microphone and camera to `/etc/fambuddy/capture.json`, and the device rules to drop-ins: `fambuddy-capture.service.d/audio.conf` allows only the microphone card's capture PCM and control node, `camera.conf` only the camera. The unit templates allow no sound device themselves. Real audio, camera, indicator and wake recognition need hardware verification.

### Upgrade an existing Pi

The upgrade stops capture and the indicator itself and starts them again afterwards, so no mute is needed. Keep a current backup of identity and encrypted storage. Then run the same one command (`--version v0.2.0` picks a release). The installer finds the existing installation and upgrades it.

Upgrade reuses the installed parent origin and trusted LAN ranges. When the one-command installer upgrades a Buddy that has moved to another home network (for example a new Wi-Fi), it detects that network the same way a fresh install does and trusts it as well, keeping the installed ranges, and says so ("FamBuddy is now on home network 192.168.20.0/24; allowing it too."). Without that, the Buddy's firewall refuses the parent app from the new network and the app shows "The FamBuddy is unavailable." Nothing is added when the Buddy is still on an installed network, when it is on several networks at once (choose with `--lan`), or when the network cannot be read. An explicit `--lan` (repeatable) is used exactly. The unattended signed updater never widens access: it keeps only the installed ranges. Advanced `--app-origin` overrides remain available. The native upgrade starts the installed hub and agent if they are stopped and checks that the agent authenticates to the hub (before it downloads anything else) and preserves existing identity/keys/database, every `agent.json`/`capture.json` setting and optional service state; `--redetect`, `--screen` and `--no-screen` change hardware settings on purpose. Its backup/rollback path is described in the [runbook](fambuddy-pi-security.md).

A [Sibling](#install-a-sibling) is upgraded the same way, by running the installer again; it keeps its role.

Installs and upgrades of a Buddy also enable the signed updater (`fambuddy-updater.timer` and `.path`). It installs nothing until a parent presses "Update now" or turns automatic updates on; see [Signed updates](updates.md) for how it works, how to turn it off and how to roll back.

### Upgrade from a local build

To try a branch before it is released, build on the workstation and install that build with `--local`. The installer checks the same checksums and runs the same steps as for a release.

On the workstation:

```sh
bash scripts/build/build-raspberry-pi.sh
scp -r target/raspberry-pi "<PI_USER>@<PI_HOST>:vbuddy-upgrade"
```

On the Pi, after muting Buddy and stopping capture/indicator services:

```sh
cd ~/vbuddy-upgrade
sudo bash fambuddy-pi.sh --local "$PWD"
```

A local build has no `VERSION`, so the signed updater never replaces it automatically. A Pi that still runs the earlier Python agent is upgraded the same way: the Rust upgrade replaces its units and keeps identity, keys and the database.

### Manual/offline transfer

Download the release assets on your workstation, verify them, and copy them to the Pi:

```sh
gh release download v0.2.0 --repo vulturely/vbuddy \
  --pattern vbuddy-raspberry-pi-aarch64.tar.gz --pattern SHA256SUMS --pattern fambuddy-pi.sh \
  --dir target/raspberry-pi
cd target/raspberry-pi
shasum -a 256 --check SHA256SUMS
scp vbuddy-raspberry-pi-aarch64.tar.gz SHA256SUMS fambuddy-pi.sh "<PI_USER>@<PI_IP>:~/"
```

On the Pi: `sudo bash ~/fambuddy-pi.sh --local ~ --app-origin "<PARENT_APP_ORIGIN>"`.

The installer still needs Internet access for the system packages and the pinned models (first install); for an offline installation, prepare a mirror of those beforehand.

### Build directly on the Pi

From a source checkout, install Rust and the documented Node/pnpm tools, then:

```sh
sudo sh devices/fambuddy/linux/scripts/install/bootstrap-system.sh
sh devices/fambuddy/linux/scripts/install/install-user.sh
./target/release/fambuddy-device install-models --directory models
pnpm install --frozen-lockfile
pnpm display:build
```

Provide `target/native/lib` and `target/native/share` as above, then run the fresh installer or upgrade. Native compilation targets the Pi's installed OS; use the Docker archive when you need the documented Bookworm binary baseline.

## Android: build the portable Rust library

```sh
rustup target add aarch64-linux-android
cargo build --locked --release --lib -p fambuddy-device \
  --no-default-features --features android --target aarch64-linux-android
```

Output: `target/aarch64-linux-android/release/libfambuddy_device.rlib` and dependency libraries. This compiles shared Rust services and gates out Linux ALSA/systemd/Unix-server hosts. It is not an APK or a JNI-exporting `.so`; pushing the Linux CLI with `adb` does not create a working Android Buddy.

Deploying an Android app additionally requires an Android host project, NDK toolchain for native linking, an FFI/JNI interface, platform adapters and permissions, and signed APK/AAB packaging. Those pieces are not supplied here. Android hardware audio/camera/background execution must be verified in that host. [Rust Android target requirements](https://doc.rust-lang.org/rustc/platform-support/android.html).

## iOS: build the portable Rust library

On macOS:

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build --locked --release --lib -p fambuddy-device \
  --no-default-features --features ios --target aarch64-apple-ios
cargo build --locked --release --lib -p fambuddy-device \
  --no-default-features --features ios --target aarch64-apple-ios-sim
```

Outputs are `.rlib` files under each target's `release/` directory. Use `x86_64-apple-ios` for an Intel Mac simulator. These are Rust library builds, not signed iOS apps or Swift-importable frameworks.

Native deployment needs full Xcode and the relevant SDK, an iOS host/FFI boundary and platform adapters, application entitlements/permissions, signing and an Xcode archive/TestFlight/device installation. This repository does not yet contain that host or an IPA packaging pipeline. [Rust iOS target requirements](https://doc.rust-lang.org/rustc/platform-support/apple-ios.html).

Run `pnpm verify:mobile` to check the existing ARM64 Android and iOS portable feature builds. Actual device deployment, permissions and speech quality require device testing.

## CI binaries and versioned releases

The existing self-hosted Linux CI runs checks first, then Docker builds the Pi archive on PRs, main pushes, manual runs and `v*` tags. A newer run cancels an older run for the same branch/tag. The runner needs working Docker access, permission to register ARM64 binfmt/QEMU, and `gh` for release publication. QEMU and Buildx are configured by the workflow.

Successful main pushes and manual runs on main automatically publish Pi archives as **GitHub release assets**, avoiding the Actions artifact quota. Checks, coverage and the Docker build must all pass before publication. PRs and manual runs on other branches validate without publishing. Diagnostic coverage uploads remain separate and nonblocking. Publishing uses the workflow's scoped `contents: write` token; no personal token is needed.

Automatic versions use `v0.1.<GitHub CI run number>` (for example, `v0.1.42`). The run number increases across this workflow; gaps are expected because PR and tag builds also consume numbers. Rerunning the same run reuses its tag and replaces only the generated assets. Change `AUTO_RELEASE_SERIES` in the workflow when intentionally starting another major/minor series. A superseded main commit skips publication. CI atomically reserves each automatic tag and refuses to upload if an existing tag points at another commit. The release tag points at the exact commit whose archive passed the checks; creating it with `GITHUB_TOKEN` does not trigger a duplicate workflow.

Each published archive records its tag in a `VERSION` file, and the publish step signs `SHA256SUMS` with the `VBUDDY_RELEASE_SIGNING_KEY` secret and uploads `SHA256SUMS.sig`. Without that secret it fails before creating a tag or release, so no unsigned release is published. Tags must be numeric (`v0.2.0`) to be signed. See [Signed updates](updates.md) for the key setup.

The release remains a draft until `vbuddy-raspberry-pi-aarch64.tar.gz`, `fambuddy-pi.sh`, `SHA256SUMS` and `SHA256SUMS.sig` upload successfully, then becomes the latest release that `releases/latest/download/fambuddy-pi.sh` installs. `SHA256SUMS` lists both the archive and `fambuddy-pi.sh`, so the signature covers the installer too. A failed upload leaves a draft that a workflow rerun can finish. Devices pick a release up only through the signed updater, and only when a parent allows it.

Explicit `v*` version tags remain supported when you want to choose a version yourself:

```sh
git fetch origin main
git tag -a v0.2.0 origin/main -m 'Buddy v0.2.0'
git push origin refs/tags/v0.2.0
```

Tag builds also run checks and verify the archive before publishing their matching release assets. No release is created by a PR itself.
