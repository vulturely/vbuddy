# Buddy security and native Linux deployment

The gateway owns parent authority, encrypted state and approval. The device owns local capture, enrolled-speaker recognition and authorized output. Portable Rust services live in `crates/fambuddy-device`; Linux APIs require both the `linux` feature and Linux target. Raspberry Pi indicator code is an optional Linux adapter, not a dependency of shared policy.

## Approval and data

Questions enter the authenticated gateway only after local confidence and wake checks; the voice is then matched against the enrolled voices, and speech whose voice matches none clearly is asked as a child (see below). Parent approval remains required for provider dispatch and answer playback. The device never displays raw pending reviews. Losing authority, muting or changing sessions stops capture/playback and clears private display state. Fixed pairing/listening notices cannot carry arbitrary remote text.

SQLCipher encrypts the database and WAL. Its random 32-byte key, server key and paired robot token stay outside the repository with private ownership/modes. There is no plaintext database fallback. Enrollment pipes three speaker vectors directly to the hub; raw audio and plaintext templates are not stored. No transcripts, credentials, SDP or provider diagnostics in logs.

## Native prerequisites

On the Linux/Pi host, the reviewed bootstrap script installs native audio/build tools and dedicated `fambuddy-hub`, `fambuddy-agent`, `fambuddy-capture` accounts plus `fambuddy-ipc`. It does not activate capture or initialize identity.

```sh
sudo sh devices/fambuddy/linux/scripts/install/bootstrap-system.sh
sh devices/fambuddy/linux/scripts/install/install-user.sh
pnpm display:build
```

The user installer builds the hub and native device binary and explicitly downloads the checksum-pinned offline voice. ASR models are a separate explicit operation:

```sh
./target/release/fambuddy-device install-models --directory models
```

Native speech uses the [Vosk C API](https://github.com/alphacep/vosk-api/blob/master/src/vosk_api.h) and [Piper C API](https://github.com/OHF-Voice/piper1-gpl/blob/main/libpiper/include/piper.h). Prepare ABI-compatible reviewed native builds, dependencies and license notices before deployment:

```text
target/native/lib/libvosk.so
target/native/lib/libpiper.so
target/native/lib/<required native shared libraries>
target/native/share/espeak-ng-data/<phonemizer data>
```

These are deployment artifacts, never committed source. The installer stages `lib` and `share` together with the binary and model. Installed units load `/opt/fambuddy/lib`; default phonemizer data is `/opt/fambuddy/share/espeak-ng-data`. The Vosk library path and phonemizer directory may be configured explicitly in existing device configuration. Missing libraries/models fail explicitly; no runtime package installation or interpreter fallback occurs. Retain native library/model license notices in device images. Piper licensing is separate from this repository's license.

ALSA `arecord`/`aplay`, FFmpeg with libopus/libvpx encoders, `libopus.so.0`, OpenSSL, nftables and systemd are native Linux prerequisites. Local synthesis retains the pinned LJSpeech medium ONNX model and JSON hashes in Rust `domain/deployment.rs`; ASR archives are also pinned. Provisioning validates hashes before capture/playback.

## Fresh installation

Use a fresh host identity only. The installer refuses any existing hub environment, authority key, database key, device token or identity record rather than overwriting partial provisioning.

```sh
sudo sh devices/fambuddy/linux/scripts/install/install-system.sh \
  --app-origin "<PARENT_APP_ORIGIN>"
```

Supply your exact HTTPS parent origin. Rust detects the active private LAN and local hostname; multiple eligible LANs prompt for selection. Use `--interface` for unattended selection. The Rust installation service owns private files, native bundle staging, TLS, identity, firewall and unit installation. Core gateway/agent start muted. Capture and indicator units are not installed or enabled by the fresh installer. Install those only after reviewing microphone identity, physical indication and local permissions, with `fambuddy-pi.sh --enable-listening` (it installs and enables both units, starting the indicator before capture; `--disable-listening` turns them off). Startup is never permission to activate the microphone: capture still listens only while a parent has listening on.

The [one-command installer](platform-build-deploy.md#install-on-any-raspberry-pi) (`fambuddy-pi.sh`, which runs `fambuddy-device install-system --auto`) uses this same installation and upgrade code. It also writes the detected microphone and camera to `/etc/fambuddy/capture.json` (owned by `fambuddy-capture`, mode 0600) and `DeviceAllow` drop-ins that let the capture unit open only that microphone card and camera (the agent's drop-in likewise allows only the speaker card; the unit files allow no sound device themselves, and every upgrade rewrites these from the configured devices), so they are ready when a parent enables listening; it still does not install or start capture or the indicator. With a connected display and at least 1 GB RAM it sets up the screen-only kiosk login ([Buddy screen](buddy-display.md)), and the agent's NetworkManager rule only when NetworkManager manages Wi-Fi. On upgrade it keeps every installed setting unless the administrator passes `--redetect`, `--screen` or `--no-screen`.

## Existing installation upgrade

Do not rerun fresh provisioning. Stop optional capture and indicator services before the upgrade. Prepare the native bundle and pinned models first. The new device binary must be executable by the dedicated agent account for the authenticated preflight probe; stage it outside private home directories if necessary.

```sh
sudo install -m 0755 target/release/fambuddy-device /var/tmp/fambuddy-upgrade-device
sudo /var/tmp/fambuddy-upgrade-device upgrade \
  --repo "$PWD" --binary "$PWD/target/release/fambuddy-hub" \
  --device-binary /var/tmp/fambuddy-upgrade-device \
  --models "$PWD/models/voice"
```

Upgrade reuses installed LAN and parent origin settings unless explicitly overridden. Only the interactive one-command installer, run by an administrator at the device, also trusts the single private home network the device is on now when it is outside the installed ranges, as a fresh install would; the unattended signed updater never adds a network. Preflight requires an authenticated gateway (muted for the legacy `fambuddy-device upgrade`; the one-command installer instead stops capture and the indicator itself and restores them afterwards, as the signed updater does), valid models, native dependencies, reviewed egress and valid nftables syntax before downtime. Existing configuration keys, CA, server certificate, device identity, token, database and SQLCipher key are preserved. New binaries, native library/share assets and optional UI stage together. Enabled displays require a built bundle. Existing optional units migrate; absent optional units remain absent. Capture and camera services that were running before the upgrade are started again afterwards (the one-command installer and the signed updater); ones that were off stay off.

Failures after the application swap restore the application, configuration and units, reload the old firewall and restart previously running core services. The reported private backup location supports administrator recovery. Do not delete backups or rotate keys as part of an ordinary upgrade.

The [signed updater](updates.md) runs this same upgrade unattended for a release signed with the built-in release key. It stops capture and the indicator itself instead of requiring a parent's mute (the upgrade still refuses while either runs), requires the agent to authenticate afterwards, restarts what it stopped, and installs only when a parent asked or allowed automatic updates and the Buddy is idle.

## Capture, camera and network policy

The agent and capture processes communicate through a private Unix socket with kernel peer credentials. Capture has no IP network access. A shared/exclusive runtime lease prevents microphone capture during local speech; inherited native descriptors keep exclusion if a parent dies while a child survives. Capture reacts to mute, stale settings, permission failures and session changes before reading/forwarding further audio.

Enrolled voices require three clear 128-dimensional speaker vectors. Recognition takes speech of at least about a second whose words average at least 70% confidence with none below 50%. A voice counts as an enrolled one only when its cosine similarity reaches the threshold (`speaker_similarity`, 0.8 by default) and leads the next voice by at least 0.1. Otherwise the speech is still taken, from an unrecognized speaker (an empty speaker id on the wire, nil in the hub), which the hub treats exactly like an unnamed voice: a child, whose questions never reach a cloud AI unless a parent chooses, and which never gets a parent's routing. A voice print from a webcam microphone at room distance is not stable enough to reject everything below the threshold: the same parent measured 0.07 to 0.57 against their own enrollment. Every question and answer still needs parent approval. `listen-test` shows the scores and which voice was matched. Same-speaker follow-up is bounded and resets on wake-word change, invalid recognition or authority loss. Recognition quality and false accepts/rejects still need household/device acceptance tests.

A parent can also [enroll a voice from the app](fambuddy-architecture.md#enrolling-a-voice-from-the-app). The agent only offers the hub's one-time request id in the capture settings while a parent's mute holds; the capture process records with the same lease and checks as `capture --enroll`, and only the three speaker vectors cross the socket, never audio. The agent accepts each step once for the open id, checks the vectors' shape, sends parents a fixed failure sentence rather than any text from the capture process, and fails closed on any other field.

WebRTC uses native Opus audio and FFmpeg VP8 video. PCM/JPEG capture stays transient; actual encoded media goes through DTLS/SRTP. Camera access requires both current parent camera authorization and an authenticated video offer for the same live session. TURN URLs must match configured pins; credentials arrive through authenticated signaling, never shared static device secrets. Parent mute/revocation stops tracks and native encoders.

[Reading a page](local-ai.md#reading-with-the-camera) ("read this", "help me with this") needs the camera on and a license with On-device AI. The agent never opens the camera: it offers a one-time request id in the capture settings (one reading at a time, at most one every 10 seconds, lapsing after 10 seconds unpicked or 45 seconds in all), and the capture process, still the camera's only owner, takes one photo only while the request is offered, capture is allowed and no live talk or view runs (at most one every 5 seconds), closes the camera and reads the text with Tesseract inside its own network-less sandbox. The reader is a child process with an empty environment, no file writes (`RLIMIT_FSIZE` 0), no core dumps, bounded memory, CPU, wall time and output, killed with its parent (`PR_SET_PDEATHSIG`). The photo stays in the capture process's memory, goes to the reader over a pipe, is overwritten as soon as it is read, and is never written to disk or sent anywhere; only the cleaned text (at most 600 bytes) reaches the agent, which accepts it once for the request it offered. The indicator shows `reading` (blinking) while a reading runs, and the updater treats it as busy.

The nftables policy owns only `inet fambuddy`, preserving unrelated host firewall rules. Capture UID cannot send IP traffic. Agent may use local gateway TLS plus configured media LAN/mDNS/TURN endpoints. Hub may reply to established parent/device connections and reach pinned public provider addresses over HTTPS. Unlisted destinations are denied. DNS updates and changed TURN/provider addresses require reviewed configuration updates.

Where the hardware allows [on-device AI](local-ai.md), `fambuddy-ai.service` runs the pinned llama.cpp server as a transient dedicated account (`DynamicUser=yes`) bound to `127.0.0.1:8095`, with `IPAddressAllow=localhost` only, the model read-only, no devices or capabilities, a system-call filter, a memory cap without swap and a low CPU weight. Its output goes nowhere, since questions are transcripts. The nftables policy lets only the hub account reach that port; every other local sender is dropped.

## Diagnostics and evidence

```sh
sudo /opt/fambuddy/bin/fambuddy-device verify-installed
sudo env LD_LIBRARY_PATH=/opt/fambuddy/lib /opt/fambuddy/bin/fambuddy-device benchmark-voice --models /opt/fambuddy/models
sudo env LD_LIBRARY_PATH=/opt/fambuddy/lib /opt/fambuddy/bin/fambuddy-device benchmark-recognition \
  --model /opt/fambuddy/models/vosk-model-small-en-us-0.15 \
  --speaker-model /opt/fambuddy/models/vosk-model-spk-0.4 \
  --voice-model /opt/fambuddy/models/en_US-ljspeech-medium.onnx
```

### When Buddy does not answer: `listen-test`

The listener ignores speech silently: a wrong wake phrase, low word confidence, too little speech or a voice that matches no enrolled voice (or two of them about equally) all look the same. `listen-test` shows which check turns speech away, with the real microphone, recognizer, enrolled voices and wake phrase and the same checks as the listener:

```sh
sudo systemctl stop fambuddy-capture
sudo runuser -u fambuddy-capture -g fambuddy-ipc -G audio -- env LD_LIBRARY_PATH=/opt/fambuddy/lib \
  /opt/fambuddy/bin/fambuddy-device listen-test --config /etc/fambuddy/capture.json --seconds 20
sudo systemctl start fambuddy-capture
```

Speak normally while it listens (up to 60 seconds). It prints, for each sentence, the words with their confidence, the speech length, the similarity to every enrolled voice (best first), whether the wake phrase came first and the first check that rejected it (`rejected` is `null` when the listener would accept it). It needs the agent connected to the hub, listening turned on (it refuses while a parent or the screen has the microphone muted, so it never records in a room that was told it is muted) and the microphone free; it submits nothing, plays nothing and never logs or stores what it hears, which is printed only to the administrator's terminal.

Benchmarks use fixed synthetic text, discard PCM and never open a microphone or speaker. Cold native synthesis timing includes model initialization; synthetic throughput is not speech-quality acceptance. Installed verification is read-only and requires mute; it checks configured isolation/TLS rather than requesting AI output.

Rust tests exercise real local TLS, Unix peer credentials, native ABI ownership with explicit fixtures, audio leases, two-peer Opus/VP8 media, cancellation, bounded HTTP and upgrade rollback. ABI fixtures prove the binding contract, not a real model or physical device. Physical microphone/speaker shutdown, enclosure indication, household recognition, production TURN and native Android/iOS permissions remain separate hardware/service checks. Do not present these software tests as a deployed device upgrade.
