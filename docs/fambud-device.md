# FamBud pilot device protocol

The standalone simulator now lives in [swavan/vbuddy](https://github.com/swavan/vbuddy). The cloud RobotGatewayService and server integration tests remain in Vulture.

Issue [#28](https://github.com/pokhrelbiplab/vulture/issues/28) adds a separate terminal robot agent and the versioned `vulture.server.v1.RobotGatewayService` to the existing Rust server. No physical hardware or AI provider is needed to run the simulator. Existing UI styling is unchanged; management is available through the CLI and the exported typed `createRobotService` for parent clients.

The simulator implements **displayed spelling quizzes and cancellation only** (`start_quiz`, `stop_quiz`). Speech, camera, sensors, mobility and flight are modeled protocol capabilities but are rejected in the pilot, including unknown enum values. Battery is simulated telemetry (100%); firmware is `fambud-simulator/1`. There is no generic command, tool invocation, shell, AI text parser or hardware driver. Approved question text is displayed as inert data with terminal control characters removed.

## Run locally

Start the existing Postgres/server development stack and create a child learning profile and approved **spelling** practice through Learning. The child's timetable must currently allow **robot** activity (an allowed window or parent override; study-only time blocks robots). Obtain the current parent application session from your signed-in client. OIDC access tokens and child credentials are not device credentials.

```sh
cargo build --manifest-path crates/fambud-simulator/Cargo.toml
export FAMBUD_SIMULATOR_BIN="$(pwd)/target/debug/fambud-simulator"
# Run against a separately configured Vulture server:
export VULTURE_ROBOT_ENDPOINT=http://127.0.0.1:50051
export VULTURE_PARENT_SESSION='<current parent application session>'
# Guardian creates a 2-minute, one-use pairing token for a specific profile.
"$FAMBUD_SIMULATOR_BIN" token '<profile UUID>'
export VULTURE_ROBOT_PAIRING_TOKEN='<returned pairing token>'
# Run the separate device process; the credential is returned once and written
# to a new private file (0600 on Unix). Do not commit or share this file.
"$FAMBUD_SIMULATOR_BIN" pair /tmp/fambud.credential 'FamBud simulator'
unset VULTURE_ROBOT_PAIRING_TOKEN
"$FAMBUD_SIMULATOR_BIN" run /tmp/fambud.credential
```

In a second terminal with the parent environment set:

```sh
"$FAMBUD_SIMULATOR_BIN" list '<profile UUID>'
"$FAMBUD_SIMULATOR_BIN" issue '<device UUID>' '<approved practice UUID>' 1
# Uses a fresh command UUID and nonce; expires in at most 5 minutes.
"$FAMBUD_SIMULATOR_BIN" cancel '<command UUID>'
"$FAMBUD_SIMULATOR_BIN" revoke '<device UUID>'
```

Type an answer at each displayed prompt. `/quit` or Ctrl+C stops the process. Restart `run` with the same credential file to resume a still-live quiz at the server's current question. Parent cancellation/revocation and expiry are checked every five seconds; the server rejects stale answers immediately. Polling/heartbeat RPC deadlines are five seconds, connection attempts three seconds. Failed requests clear the local prompt; polling recovers the authoritative position, including after a response was lost. The simulator never blindly resends an answer event. Outside loopback, the CLI requires HTTPS; use a trusted server certificate.

## Ownership and lifecycle

Parent methods use the existing parent session service and check a stored parent account, current family membership and explicit guardian relationship under the profile lock. Family admin status alone does not grant access. Pairing tokens and per-device credentials contain 244 random bits and are stored only as SHA-256 hashes. Token redemption and device creation commit atomically; concurrent redemption has one winner. Expiry and guardian authority are rechecked at redemption. Pairing binds the device to a profile/family; credentials cannot access the parent or child APIs. Device authentication rechecks the pairing guardian and revocation on every request. Revocation cancels pending commands and learning sessions; pair again to get a new credential.

Commands contain `command_id`, target device, protocol version, nonce, session correlation and expiry. The only creation operation accepts a pinned practice ID/version, never arbitrary prompt or AI instructions. Guardian authority, robot timetable and the existing latest-approved practice/source delivery gate are checked at creation and again on poll, ACK and answers. Only spelling sets are accepted. The database enforces tenant ownership, unique command IDs and per-device nonces. A device has at most one live quiz. Duplicate IDs/nonces remain unusable after completion. Offline commands expire rather than accumulate.

Lifecycle: `queued → accepted → running → succeeded`; accepted/running can fail, and parents can cancel any live state. Expired commands become `expired` and their learning sessions become cancelled on the next device poll, heartbeat, parent list or command issue. No background expiry worker is required: every execution path checks expiry before accepting work. ACKs are state transitions, not proof of learning completion; duplicate/backward/terminal ACKs fail. Only the final graded answer marks success. A lost ACK response is recovered by polling the committed state.

Each answer includes a one-use event UUID and exact question position. Grade calculation, learning answer, robot event and command/session completion commit in one transaction. Duplicate event IDs, nonce mismatches and repeated positions fail without creating extra answers. Private answer keys never enter device DTOs. Robot attempts appear in the existing guardian learning-attempt review alongside child attempts. Heartbeats persist battery/firmware/last-seen; a device is connected only while unrevoked and seen within 30 seconds. Heartbeats cannot add capabilities.

## Local validation and recovery

In this repository, run `pnpm verify` to check the local gateway, device runtime and simulator. To verify the simulator against the real cloud gateway, first build it and export its absolute path:

```sh
cargo build --manifest-path crates/fambud-simulator/Cargo.toml
export FAMBUD_SIMULATOR_BIN="$(pwd)/target/debug/fambud-simulator"
```

Then, in the separate Vulture checkout with a disposable PostgreSQL database:

```sh
VULTURE_TEST_DATABASE_URL=postgres://user:password@localhost:5432/disposable_db \
  cargo test -p vulture-server separate_simulator_process -- --ignored
```

The ignored integration suite also requires local MinIO with the private bucket `vulture-issue21-tests` on port 59000, and Tesseract/Ghostscript for OCR. The robot process integration test starts its own real tonic server on an ephemeral loopback port, pairs the built simulator executable, restarts it during a quiz, answers both prompts, checks parent review and revokes the credential. Other robot tests cover concurrent token consumption, expired tokens, family/profile isolation, guardian removal, unsupported hardware, replay, busy devices, timeouts, cancellation and schedule/approval changes. Browser tests run in Chromium and WebKit; native/mobile platform builds are separate.

The additive migration runs after learning contracts/timetable migrations under an advisory lock and is safe to repeat. Legacy unbound robot rows remain unusable; no guardian is inferred. Device/profile family linkage is enforced by a composite foreign key. Recovery: restart the server with the same database and restart the simulator with its credential file; live commands resume, expired commands cannot run. If the credential is lost or the pairing guardian is removed, revoke the old device and pair again. Roll back the application first while retaining the additive schema; do not drop learning records or rewrite command history. Pairing rows may be pruned after expiry; retained command/event history deliberately prevents replay.
