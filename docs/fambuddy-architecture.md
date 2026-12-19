# FamBuddy architecture and platform boundaries

FamBuddy is a device role, not a Raspberry Pi product. An Android phone, iPhone or Linux device can implement that role. The home gateway is a separate role: it owns parent authority, approval state and encrypted storage. Hardware selection must not change either approval gate.

A family may also run a headless Buddy (the hub alone, with skills such as a bigger model) and let Buddies ask each other for help; see the [design proposal](buddy-mesh.md).

## Responsibilities

| Layer                  | Location                                | Responsibility                                                                                                              |
| ---------------------- | --------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| Domain                 | `crates/fambuddy/src/domain`            | Exact-content approval state machine and shared errors/configuration; no HTTP, SQL or hardware dependencies                 |
| Protocol               | `crates/fambuddy/src/protocol.rs`       | Internal application command and response values; external schema lives in `crates/fambuddy/proto`                          |
| Application            | `crates/fambuddy/src/application`       | Separate parent, device and dispatch workflows; repository and provider interfaces; no SQL                                  |
| Storage                | `crates/fambuddy/src/storage/sqlcipher` | SQLCipher connection and transaction implementation; identity, devices, turns, provider configuration and talk repositories |
| gRPC API               | `crates/fambuddy/src/api`               | Protobuf conversion, bearer metadata, gRPC status mapping and routing                                                       |
| Server                 | `crates/fambuddy/src/server`            | CLI, TLS listener, configuration and lifecycle                                                                              |
| Provider adapter       | `crates/fambuddy/src/providers`         | Controlled external AI HTTP dispatch                                                                                        |
| Device runtime         | `crates/fambuddy/src/device`            | Platform-neutral wake/known-speaker eligibility, settings freshness and suspension behavior                                 |
| Linux adapter          | `crates/fambuddy-device/src/adapters/linux`                | Local Vosk, ALSA, IPC and deployment integration; separate transport, bridge, playback and recognition files                |
| Raspberry Pi accessory | `crates/fambuddy-device/src/adapters/linux/indicator.rs`         | ACT indicator only; no Pi hardware assumptions in the shared runtime                                                        |
| Simulator service | `crates/fambud-simulator/src/application/services` | Pairing, parent commands, polling, acknowledgement, answer and recovery workflows |
| Simulator repository | `crates/fambud-simulator/src/storage` | Typed device credentials, exclusive private file creation and durable writes |

The [coding guide](coding-guide.md) defines the mandatory dependency direction for all these layers. CLI and protocol handlers parse and render; services own workflows; repository adapters own persistent storage. Runtime microphone/camera/socket/LED I/O stays in platform adapters. Temporary-file setup in tests is not application persistence.

```mermaid
flowchart TD
  Phone[Android / iOS device adapter] --> Protocol[Protobuf device contract]
  Linux[Linux device adapter] --> Protocol
  Parent[Paired parent dashboard] --> API[gRPC / gRPC-Web API]
  Protocol --> API
  API --> Application[Application workflows]
  Application --> Domain[Approval policy]
  Application --> Repository[Transactional repository interfaces]
  Repository --> SQLCipher[SQLCipher adapter]
  Application --> Provider[Approved provider interface]
  Provider --> HTTP[External AI HTTP adapter]
```

Module entry files contain declarations and exports. SQL stays inside the storage adapter. Application workflows receive transaction interfaces, not raw database connections. The adapter owns rollback-on-drop and commit; the application commits a consumed claim before network dispatch or playback. Named `ProviderConfig`, `NewTurn`, `TalkLease` and `PlaybackClaim` values replace unrelated positional values at storage boundaries.

## gRPC contract and generated clients

`crates/fambuddy/proto/vulture/fambuddy/v1/gateway.proto` is the external contract. `FamBuddyGatewayService` exposes typed `PairPhone`, `ParentCommand` and `DeviceCommand` RPCs. Command variants are protobuf `oneof` messages, review digests and PCM are bytes, and stages are enums. There is no JSON blob inside an RPC and no `/fambuddy/parent`, `/fambuddy/device` or `/fambuddy/pair-phone` JSON endpoint.

The `vps_` session `PairPhone` returns is an idle window (`domain::session::LIFETIME_MS`, thirty days), not a fixed life: every authenticated parent command restarts it once a quarter of it has gone, so an app in use is never signed out, while one left unopened for a whole window lapses and cannot be revived by retrying. A lost phone therefore keeps home-network authority for up to a window, so a parent ends that one session instead of the family's: `ParentCommand::ListPhones` shows the family's live sessions, each with when it paired and when it was last used, and `ParentCommand::RevokePhone` ends one of them, taking its talk and its relay channels with it. The same pair is at the device as `fambuddy-hub list-phones` and `fambuddy-hub revoke-phone <id>`, and both are allowed over the relay, because away from home is when a phone tends to be missed. The family is always taken from the caller's own token, an endpoint grant's inert `phones` row is never offered or accepted as a session, and `revoke-phones` remains for signing out the whole family. A family holds `domain::session::MAX_SESSIONS` live sessions at once, eight, the same number of relay channels the household may hold: pairing a ninth phone pushes out the session used longest ago, which also reclaims the channel enrolled under it. Without that, a phone reinstalling the app - which the hub cannot tell from a new phone, since pairing carries no device identity - left its old session live for a whole window, and a household could reach the channel limit through sessions it had abandoned. The window is long because this session only works on the home network, where a family that is away cannot renew it. Away-from-home access is a separate `vrp_` endpoint grant, which the local gateway refuses outright and a parent revokes together with the pairing.

Native clients use HTTP/2 gRPC over verified TLS. The browser uses the repository's Connect generated-client/gRPC-Web transport against the same Tonic service, with canonical service paths and the `/rpc` prefix. TLS termination remains in the server layer. Setup and controls live inside the Vulture app; the device serves APIs only and allows the explicitly provisioned Vulture HTTPS origin. The standalone local household service does not change the existing profile-based `RobotGatewayService` contract.

Rust bindings are generated by the feature-gated build script. In the Vulture checkout, run `pnpm generate:fambuddy` to regenerate its tracked TypeScript bindings from its versioned contract snapshot. All native clients are generated as Rust by the Cargo build script; no interpreter stubs or runtime are generated.

Native Linux calls disable retries and proxies, pin the configured CA, and have a three-second deadline. Browser calls omit cookies, disable redirects/caching, and have explicit deadlines with no retry interceptor. Requests are limited to 16 KiB; responses to 256 KiB. Application approval and playback checks are unchanged. Local capture IPC remains a network-isolated Unix socket; external AI still uses its provider's HTTPS API after approval.

Prepare transport verification without installing microphone models:

```sh
pnpm verify
```

Transport tests require OpenSSL and loopback port access. They cover native gRPC approval gates, gRPC-Web binary framing, and the generated Rust Tonic client connecting to Tonic over verified TLS. These are local integration tests, not deployed phone/hardware evidence.

## Feature and target isolation

The default Cargo build contains only the domain and protocol. Optional features are additive and independently checked:

| Feature             | Included responsibility                                                         |
| ------------------- | ------------------------------------------------------------------------------- |
| `application`       | Workflows and persistence/provider interfaces                                   |
| `grpc`              | Generated protobuf/native gRPC bindings without application or storage          |
| `grpc-api`          | Application plus Tonic/gRPC-Web transport                                       |
| `storage-sqlcipher` | Application plus encrypted persistence                                          |
| `provider-http`     | Application plus external provider adapter                                      |
| `server`            | Explicit gateway executable composition                                         |
| `device-runtime`    | Portable device eligibility logic; no server, database or HTTP dependency       |
| `device-android`    | Device runtime; Android platform entry selected only on `target_os = "android"` |
| `device-ios`        | Device runtime; iOS platform entry selected only on `target_os = "ios"`         |
| `device-linux`      | Device runtime; Linux platform entry selected only on `target_os = "linux"`     |

Standard `#[cfg(all(feature = "…", target_os = "…"))]` guards prevent one platform's entry point from being compiled as another platform. Enabling every feature on a host does not select foreign OS bindings. Platform modules currently expose identity and construct the shared runtime; they do not implement native audio engines. Features alone do not grant microphone permission or demonstrate privacy enforcement.

Build the gateway explicitly:

```sh
cargo build --manifest-path crates/fambuddy/Cargo.toml --features server --bin fambuddy-hub
```

`pnpm verify` compiles each feature independently, checks the combined build, runs portable-device and gateway tests, and builds the gateway. `pnpm verify:mobile` cross-checks Android and iOS targets; install the `aarch64-linux-android` and `aarch64-apple-ios` Rust targets first. These checks do not build or install a phone application.

## Family AI answers

Every question needs a parent's exact approval before it is answered and every
answer needs a separate exact approval before playback. The device's provider
setting chooses who answers an approved question:

- `parent_device` (stores no key, model or endpoint): approval moves the turn to
  `AwaitingAnswer` without dispatch. The approving parent app answers with the
  family key it holds and sends `ParentCommandRequest.answer` (`AnswerTurn`).
  The hub accepts it only for `parent_device` turns, with the same scope, stage
  and expiry checks as a provider answer, then requires the answer approval.
- A provider key on the device (OpenAI, Anthropic Claude, Google Gemini, xAI
  Grok, or an OpenAI-compatible host in `FAMBUDDY_PROVIDER_HOSTS`): the hub calls
  the fixed HTTPS vendor endpoint after approval. Provisioning pins all vendor
  hosts in the hub's hosts file and firewall. The parent app sends this setting
  only over the local gateway.

Saving a provider cancels in-flight turns. Vulture is not in either path; the
former Vulture-hosted AI provider and the `--vulture-origin` install option were
removed.

A parent may also ask the device's AI directly with `ParentCommandRequest.ask`
(`AskBuddy`). Asking counts as the question approval: the hub creates a turn for
the asking parent (needing an unmuted device without a live talk, within the
usual pending-turn limit) and then handles it exactly like an approved question,
so only that parent may answer it with `parent_device`. The answer still needs
the parent's approval before it is spoken.

### Asking for a different answer

A parent reviewing a pending answer may send `ParentCommandRequest.revise`
(`ReviseTurn`) with an instruction (1–500 characters, no control characters other than line breaks and tabs)
instead of approving or editing it. The device must be unmuted. The turn keeps
the question as asked (or as a parent last edited it); the hub writes a new
request from that question, the pending answer and the instruction, shortening
the answer if needed so the request stays within the usual 8,000-byte limit.
The turn's revision changes, so the receipt for the old answer approves
nothing. The request is then routed exactly like an approved question: to the
provider revision recorded in the turn's scope (never the current provider; if
the provider was changed meanwhile the revision is refused), or, for
`parent_device`, back to the revising parent's app, which reads it from the
`AwaitingAnswer` review and answers with `AnswerTurn` as usual. Either way the
new answer waits for approval again. The question stays with the turn while its
answer is spoken and is erased with the turn when the device completes playback
or the turn is cancelled; it is never logged.

### What parents see of each turn

`TurnReview.text` is the reviewed text for `QUESTION_PENDING` and
`ANSWER_PENDING`, the question for `AWAITING_ANSWER` (parent-device AI) and
`NEEDS_PARENT`, and the approved answer for `ANSWER_APPROVED` and
`PLAYBACK_CLAIMED`, kept until the device completes it. `TurnReview.question`
is the question an answer replies to (empty while the question is itself under
review, for the fixed reply and for an announcement). A parent's announcement
(`Announce`, "Say it" in VFAM) is created already approved
(`Turn::announcement`, `answered_by` `PARENT`, destination
`Local announcement`), so parents see it as `ANSWER_APPROVED` with its text and
then `PLAYBACK_CLAIMED`; it has nothing to approve, and a parent may stop it before it is spoken. Before this, an
approved turn's text was empty, which VFAM showed as an empty "Answer approval"
card.

Turn text retention: an approved answer's text and its question now stay in the encrypted
turn record while it waits to be spoken and while it is spoken, so parents can see what is
being said. This is intended. It is bounded by the turn's expiry (at most 5 minutes) and
erased (`body=NULL`, SQLCipher `secure_delete`) when the device completes playback, the turn
is cancelled, or it expires and is pruned. A parent may still cancel an approved answer
before it is spoken.

### Conversation history

An approved question is sent to its AI with the earlier exchanges of the same
conversation (`domain::conversation`), so a follow-up such as "and how far is
it?" can be answered:

- A conversation is one device and one known speaker: an enrolled voice, or the
  paired parent app for `AskBuddy`. A voice the device could not tell apart (nil
  speaker) has no history. One child's history never reaches another child's or
  a parent's question.
- An exchange is the approved question (as last edited) and the approved answer,
  recorded when the device claims that answer for playback. Rejected, cancelled,
  expired and unanswered turns are never recorded, and an exchange is deleted if its
  turn is cancelled while it is spoken. The fixed reply, announcements and text read
  from a page with the camera are not exchanges.
- History never crosses destinations. Each exchange records the destination revision
  (provider configuration) it was approved under and whether its question was sent to
  an AI away from the device (the provider, a parent-chosen cloud AI or a parent
  device's AI; `Turn::sent_away`, kept when a parent edits the answer). A request is
  sent only exchanges of its own destination revision; a request to an AI away from the
  device gets only exchanges whose questions already went there, so a question that was
  answered only on the device (by the on-device AI or a parent) never reaches a cloud AI
  or a parent device's AI. The on-device AI may get both. Saving or changing the
  provider deletes the device's exchanges.
- At most the newest 10 exchanges from the last 30 minutes, up to 4,000
  characters together, are sent, oldest first. An exchange that does not fit ends
  the history. Exact calculations (`Task::Math`) are sent alone.
- Each provider gets role-alternating messages before the question: `user` /
  `assistant` for OpenAI, OpenAI-compatible hosts, Claude and the on-device model
  (after its system instructions), and `user` / `model` contents for Gemini.
- For `parent_device`, an `AWAITING_ANSWER` review carries the history in
  `TurnReview.history` only in the view of the parent who approved it, the only one who
  may answer; other parents see the question without it. No other review carries history.
- Exchanges live in the encrypted `conversation_exchanges` table (secure delete).
  They are deleted after 30 minutes, when the device is muted or revoked, when the
  provider changes, when the voice is removed, when a parent device signs out or is
  revoked (for that parent's own questions) and on an administrative reset. They are
  never logged and never leave the hub except as above. The relay carries the hub's
  JSON end to end encrypted, so the Vulture server needs no change.

### Who asked and who answered

Parents name enrolled voices with `LabelVoice` (a name of 1–40 characters,
trimmed, no control characters, and the role `CHILD` or `PARENT`); the speaker
must be enrolled on that device. Parent snapshots list every enrolled voice of
their devices in `GatewayOutput.voice_labels`, unlabelled ones with an empty
name and `ASKER_ROLE_UNSPECIFIED`; devices never receive labels, and voice
samples are never part of parent output. An unlabelled voice is treated as a
child's.

Each new turn records its origin, shown as `TurnReview.origin`: a spoken
question has the voice's label (or an empty name and `CHILD`) and channel
`voice`; a parent's own `AskBuddy` question has role `PARENT`, channel `app` and
an empty name, because the hub does not store parents' names. Turns stored
before origins existed read as unspecified. `TurnReview.answered_by` says who
wrote the pending answer: `PROVIDER` (the device's provider), `PARENT_DEVICE`
(`AnswerTurn`) or `PARENT` (a parent's edit of the answer, or an announcement).

`domain::policy::is_child_request` holds the family rule: a request whose asker
is a child or unknown is answered only by the FamBuddy's on-device AI and is
never sent to a cloud AI by the hub on its own; only a parent's explicit choice
(`AskCloud`) may send it to the cloud. `answered_by` is `LOCAL` for an
on-device answer and `CLOUD` for one a parent chose the cloud for.

### On-device AI

Where the hardware allows it and the device's license includes
`fambuddy.on_device_ai`, a pinned llama.cpp server with a pinned model runs on
the Pi, reachable only by the hub over loopback. The family's AI mode
(`ConfigureAiMode`: local only, local first, cloud only) decides who answers a
parent's question; a child's question goes only to the on-device AI, and when
it cannot answer, the FamBuddy says a fixed sentence without approval and the
turn waits for a parent (`TURN_STAGE_NEEDS_PARENT`), who may answer it, cancel
it or choose `AskCloud`. Every answer still needs approval before it is spoken.
See [On-device AI](local-ai.md).

A story request ("tell me a bedtime story about a dragon") is routed like any
question and, when the on-device AI tells it, gets the story instructions and a
longer answer and time budget (`domain::local_ai::Task::Story`). When a question
is a calculation or a linear equation the calculator reads with certainty, the
on-device answer's final number must equal the exact result
(`domain::actions::Expected`); otherwise it counts as no answer and the request
follows the usual next step.

### Basic actions

The time and date, timers, volume and "stop listening", and the calculator are
done by voice without any AI (`domain::actions` in the `fambuddy` crate matches
fixed English phrases and does the arithmetic; the full phrase list is in
[On-device AI](local-ai.md#basic-actions)). They live in the device agent
(`fambuddy-agent`, `application::services::actions` and `domain::timers` in
`fambuddy-device`): the agent already sees every recognized request before it
is submitted, owns the clock, the speaker volume and the screen's mute, and can
answer at once in its own voice. A matched request never becomes a turn and
never reaches the hub's question flow, an AI or any cloud; it is spoken only in
the device's own Piper voice, never the family server's. The reply is fixed
text or an exact result, so it needs no approval. The agent reports it to the
hub with `DeviceCommand.action_spoken` (`ActionSpoken`, at most 300 bytes),
which the hub shows to parents as a live caption and never stores. Volume and
mute go through the screen's own controls: a voice may mute the FamBuddy at its
screen (only on a device with a screen, where it can be undone) and never lift
any mute. Timers live in the agent's memory (at most three, up to 24 hours) and
ring with a short spoken cue when the FamBuddy may speak.

Story routing and the arithmetic check live in the hub, which owns turns,
routing and the on-device AI.

### Reading with the camera

"Read this" and "help me with this" (`domain::actions::reading`) are matched by
the agent like basic actions. With a camera, a license with On-device AI and the
camera on, the agent says a cue and offers the capture process a one-time photo
request; the capture process takes one photo, reads it with Tesseract in its
network-less sandbox and returns only the cleaned text. The agent sends it with
`SubmitQuestion.reading`; the hub (`application::services::reading`) checks it
again and records either a read-out answer (`answered_by: LOCAL`, destination
"Read from the camera") or a question about the page routed like any other.
Both wait for approval. See [Reading with the camera](local-ai.md#reading-with-the-camera).

### Approval notices to the family server

When a turn starts waiting for a parent (a new question, an edited question or
answer, an answer received from a provider, the on-device AI or a parent device,
including after a revision, or a child's question the on-device AI could not
answer, sent as `APPROVAL_KIND_QUESTION`), a hub with remote approvals enabled calls the family server's
`FamBuddyRegistryService.NotifyApproval` so it can alert parents who are away.
The request carries only the channel, the kind (`APPROVAL_KIND_QUESTION` or
`APPROVAL_KIND_ANSWER`) and the turn's random id, authenticated with one of the
device's remote channels (`Bearer vfr_…`); what was asked or answered is never
sent. The notice is sent in the background after the change is committed, with
a 3-second connect and 5-second request limit; a failure (including the
server's rate limit) is ignored and never affects the command, and parents
nearby still see the turn. Without remote approvals (no `FAMBUDDY_RELAY_ORIGIN`
or no channel for the device) nothing is sent. The server keys notices by turn
and kind, so a turn's question and its answer each alert once; a repeated notice
alerts nobody again. A revised answer reuses the turn and kind, so the family
server does not alert for it again (parents with VFAM open are still notified).
The vendored `contracts/vulture-server/vulture/server/v1/fambuddy_registry.proto`
is copied unchanged from swavan/vulture commit
`c4eaf503b5b293b611fbe5536c4bc3c7d9664b18`; the hub uses only its additive
`NotifyApproval` RPC from that update.

## Buddy names and Siblings

Every Buddy has a name a parent gives it (`ParentCommandRequest.rename`,
`RenameBuddy`): trimmed, 1 to 40 characters, no control characters
(`INVALID_ARGUMENT` otherwise), and unique among the family's Buddies on the hub
whatever the case (`ALREADY_EXISTS`); the parent app checks across hubs. It is
stored in `devices.name` and returned in every `DeviceSettings.name`. The name
is display text only: it never goes into a prompt or a command, and the device's
identity stays its id and certificate.

`DeviceSettings.role` says whether the hub is a **Buddy** or a headless
**Sibling** (docs/buddy-mesh.md). The installer sets `FAMBUDDY_ROLE=sibling` in
`hub.env` for a Sibling; unset or `buddy` is a Buddy, and any other value stops
the hub from starting. A Sibling has no agent, microphone, speaker, camera or
screen, so it refuses with `FAILED_PRECONDITION` ("A Sibling has no microphone,
speaker, camera or screen.") every parent command that needs them (listening,
wake word and mute, camera, captions, screen and screen PIN, voices, announce,
ask, live talk, updates and turn reviews), live media, every device command and
the server voice. Listing, licenses, the AI mode, providers, names, revoking and
`GenerateHomework` work as on any Buddy. A Sibling uses the same
`fambuddy.on_device_ai` license.

## Enrolling a voice from the app

A parent may add a voice from the app instead of at the device
(`ParentCommandRequest.enroll_voice`, `EnrollVoice` with the new voice's name and child or
parent role). The hub refuses it on a Sibling and when the device already has 8 voices
(`FAILED_PRECONDITION`), mutes listening (enrollment needs the microphone free, and the
device reloads its voices before a parent lets it listen again) and records a one-time
request with its own id that expires after two minutes
(`domain::enrollment::Enrollment`). Parents and the device see it in
`DeviceSettings.enrollment` (`VoiceEnrollment`: waiting, recording, done or failed, with
a reason); a request past its time reads as failed. A newer request replaces the old one.

The device reports `ReportEnrollment` (recording, or failed with a reason of at most 200
characters) and then `SubmitEnrollment` with three to eight 128-value speaker vectors,
never audio. The hub accepts the vectors only for the open request's id, while listening
is still muted, with the same checks as enrollment at the device; it stores the voice
with the parent's label and marks the request done with the new voice's id. Anything
else is refused (`FAILED_PRECONDITION`), and an answered request cannot be answered again.

On the device the agent keeps the latest `DeviceSettings.enrollment` and offers its id to
the capture process in the capture settings (`"enroll"`) only while the request is open
(waiting or recording, and not past `expires_at` by the device clock too), the hub is
fresh and a parent's mute holds; otherwise `"enroll"` is null
(`application/services/bridge/linux/enroll.rs`). The capture process, still the
microphone's only owner, acts on an offered id once, while it reads muted and nothing is
said: it sends `{"action":"enrolling","request":id}`, which the agent forwards as
`ReportEnrollment` recording; it then records three phrases with the speaker model
already loaded, under the same audio lease and checks as `fambuddy-device capture
--enroll` and within 60 seconds (`application/services/enrollment.rs`), and stops at once
when the agent stops offering the id (listening unmuted, a newer request, the hub lost).
It sends `{"action":"enrolled","request":id,"samples":[...]}` with the vectors, or
`{"action":"enroll_failed","request":id,"reason":"speech"|"microphone"}`; the agent
turns the reason into a fixed sentence for parents (`ReportEnrollment` failed), never the
capture process's own text, and forwards vectors as `SubmitEnrollment` only after checking
the hub's shape rule (three to eight vectors of 128 finite values). The agent starts and
answers each id once, records the step before it sends it, and never resends a lost reply;
a step for a request that is not open, or already taken, is ignored (`"ok": false`), and
any other field or shape is refused and the agent fails closed. Nothing is said: speech is
blocked while muted, so the app tells the person what to say. The agent fetches the new
voice with the roster when a parent turns listening back on.

## Live captions

When a device claims an approved answer for playback, the hub keeps an
in-memory caption (device, turn, text, start time) until the playback expires.
Completing or cancelling that turn, muting or revoking the device, or starting a
live talk clears it. Captions are never stored. Parent snapshots
(`GatewayOutput.captions`, including the `WatchParent` stream, which updates as
soon as a caption starts or stops) list them only for the family's devices with
captions on (`DeviceSettings.captions_enabled`, on by default); devices never
receive them. Remote approval snapshots are scoped to the bound device as usual.

A basic action's reply (`ActionSpoken`, see [Basic actions](#basic-actions)) is
shown the same way for 15 seconds under a random turn id that belongs to no
turn. The hub refuses it while the device is muted or in a live talk, and when
it is empty, longer than 300 bytes or has control characters.

## Screen PIN

A parent sets a 4–8 digit screen PIN per device (`ConfigureScreenPin`; an empty PIN removes it). The device's own screen needs it before changing Wi-Fi. The hub stores only `pbkdf2-sha256$100000$<salt>$<hash>` (PBKDF2-HMAC-SHA256, 16-byte random salt, `ring`), never the PIN, and settings report only `screen_pin_set`. The device checks a PIN with `VerifyScreenPin`: a wrong PIN, or none set, is `PERMISSION_DENIED`; after 5 wrong PINs in a row every try is refused with `RESOURCE_EXHAUSTED` for 5 minutes. The failure count and lock are stored, so a restart does not reset them; setting or removing the PIN does.

## Signed updates

A parent switches automatic updates per device (`ConfigureUpdates`, off by default) and can ask for the available release now (`install_update`, refused unless a newer release is `AVAILABLE` or a failed one may be retried). The device reports its updater's view with `ReportVersions` (release tags such as `v0.1.57`, or empty); a pending request is cleared once the device reports `INSTALLING`, `FAILED`, or runs the available release. Settings expose `auto_update`, `installed_version`, `available_version`, `update_state` and `update_requested`. The hub only records; the device's root updater verifies and installs. See [Signed updates](updates.md).

## Licenses

Paid features (on-device AI, remote access, server alerts, live camera) need a FamBuddy license from the Swavan App Platform (SAP); everything else works without one. A parent installs a license per device with `InstallLicense` (parent command 22; an empty token removes it). The hub verifies it offline with SAP's pinned FamBuddy key (vendored `swavan-license-protocol`), stores the token in SQLCipher (`devices.license`, added if missing) and reports only `DeviceSettings.license` (state, edition, features, expiry), evaluated at each request so expiry needs no action. See [Licenses](licensing.md).

## Parent stream lifetime

`WatchParent` re-checks the parent's access every five seconds and on every
change. A storage hiccup is retried at the next check; three in a row are sent
to the parent and end the stream. Any other failure, such as revoked access,
ends it at once (fail closed). A parent app that has not taken the previous
snapshot within 15 seconds is treated as gone. The hub sends HTTP/2 pings every
20 seconds (10-second timeout) so idle home-network connections stay open and
vanished parent apps are noticed. The parent app reconnects on its own when a
stream ends.

## Local spoken feedback

The Linux bridge has a default-enabled boolean `voice_feedback` setting in its existing agent configuration. It uses the checksum-verified offline voice and configured local speaker for two fixed system cues: "I am paired" after the first authenticated gateway settings connection in that process, and "I am listening now" after trusted local wake recognition. Set the option to `false` to disable both; provisioning sets the default and upgrades preserve an existing preference.

Pair status can play while the microphone is muted, without activating capture or granting answer authority. It is suppressed when the first connection is already busy with a live session or approved answer and is not replayed on ordinary polls or reconnects. Wake feedback requires fresh unmuted settings, an enrolled speaker or speech whose voice matched none clearly (asked as a child), the existing recognition confidence checks and the configured wake prefix. An ordinary same-speaker follow-up does not repeat the cue.

The capture service stops/reaps the microphone and resets its recognizer before requesting wake feedback, then resumes with a fresh same-speaker follow-up window. The bridge keeps watching authenticated settings while speech runs; notices serialize with other audio and stop after lost authority. This path accepts fixed cue types only, never arbitrary text, and never creates/completes an approved answer claim. Local IPC framing and capture-account authentication remain in place.

A runtime audio-exclusion lease beside the capture socket prevents pairing speech from overlapping a microphone that survived an agent restart or an active enrollment recording. Capture/enrollment hold the microphone side until the recorder has stopped; local speech requires exclusive access. Recorder and speech children inherit their lease so surviving audio processes continue blocking conflicting I/O after parent failure. Busy enrollment suppresses the cue rather than recording the device's own voice. The agent's systemd runtime directory is preserved across restarts so every process continues locking the same inode; no credential or transcript is stored in this lease file. Deploy coordinated agent/capture updates with capture stopped, as required by the upgrade preflight.

The portable Rust runtime exposes `Feedback::{Paired, Listening}`, `set_feedback_enabled(bool)` and `take_feedback(now)` for native Android/iOS/Linux hosts. At most two fresh cue events can wait; events expire after two seconds, and deactivation or wrong-device settings discard pending speech. Native hosts must use their local playback adapter, pause microphone resources during a cue and retain all existing authority checks. The event contract does not implement native audio engines or establish physical-phone behavior.

## Family server voice

Answers and cues are spoken in the family Vulture server's Piper voice when it is reachable, and in the device's own voice otherwise. Both use the same `en_US-ljspeech-medium` model, so the two voices sound alike.

- **Path:** the device asks its local hub with `SpeakDevice`, for its current approved answer (`turn` and `text`) or a fixed cue. The hub checks that the device holds that answer's playback claim (or, for a cue, that it is unmuted and not in a live talk), then calls Vulture's `FamBuddyRegistryService.SynthesizeSpeech` with one of this device's confirmed remote-approval channels (`Bearer vfr_…`). It streams the audio back as 16-bit mono PCM in pieces of at most 32 KiB.
- **No new egress:** only the hub reaches Vulture, on the relay origin it already uses. Without remote approvals enabled there is no channel, and the device uses its own voice.
- **Fallback:** if no audio arrives within two seconds, the device speaks with its own voice. Once the server's voice has started, a failure ends the phrase instead of repeating it in a second voice. Mute, live talk, expiry and the playback claim still stop playback at once.
- **Shared logic:** `application::services::voice::speak` holds this decision for every host, behind the `ServerVoice`, `PcmOutput` and `LocalVoice` ports. Linux implements them with the gateway, `aplay` and libpiper; an Android or iOS host implements the same ports.
- **Privacy:** the server makes the audio a sentence at a time and stores neither the text nor the audio.
- **Basic actions:** their replies (`Spoken::Action`) are spoken only in the device's own voice and never sent to the server.

## Parent app pairing and the hub certificate

The hub's HTTPS certificate (`/etc/fambuddy/hub/server.crt`) is signed by the device's own private authority. The Vulture parent app does not trust that authority system-wide: before pairing it shows the SHA-256 fingerprint of the certificate the hub presents, and the parent confirms it.

The easy way to confirm it is to pair from the Buddy's screen: the QR behind "Pair a phone" carries that fingerprint (see `buddy-display.md`), so there is nothing to read out or type. The hub takes it from the same PEM the transport is configured with, so what a parent is told to pin cannot drift from what the handshake presents. Comparing it by hand still works:

```sh
sudo openssl x509 -in /etc/fambuddy/hub/server.crt -noout -fingerprint -sha256
```

After the parent confirms a match, the app accepts only that exact certificate for that hub. Upgrades keep the server certificate, so a confirmed pairing survives them; replacing the certificate requires pairing again.

### Setup codes

Two one-use codes exist, and `MintSetupCode` is the only RPC that carries one. It takes a device bearer and the screen PIN, mints inside one transaction with the checks that allowed it, and answers with the code, its expiry and the hub's certificate fingerprint. The code never travels on `GatewayOutput`, which is also a parent's response body and the `WatchParent` stream payload.

| Code | Minted by | Redeemed | Lives |
| --- | --- | --- | --- |
| `vfp_…` | `fambuddy-admin pair-phone`, or the screen (`kind="lan"`) | `PairPhone`, on the home network | 2 minutes |
| `vfb1.…` | `fambuddy-admin pair-relay`, or the screen (`kind="relay"`) | the family server, on or off the home network | 10 minutes |

A relay code needs a license with Remote access and a clock a time source has corrected: it carries an absolute expiry across the trust boundary, judged with no tolerance, so minting one against an uncorrected clock would produce a code nobody can redeem. A home-network code's expiry never leaves the device, so the same clock cannot spoil it. A headless Sibling mints neither from a screen it does not have.

## Phone integration status

Android and iPhone are supported architecture targets, not yet working robot applications. Native microphone capture, offline recognition, speaker enrollment, local playback, permission handling and app lifecycle bridges remain to be integrated and tested on both systems. Do not substitute browser/cloud speech recognition or infer local recognition support from the OS name.

The shared runtime requires affirmative local transcription, enrolled-speaker matching, local playback and microphone capabilities. It starts inactive; missing capabilities deny capture. Suspension, permission loss and adapter failure must call `deactivate` and stop native microphone/audio resources. Reactivation requires fresh authenticated settings. A stale or wrong-device settings response closes capture eligibility. Follow-up speech must come from the same enrolled speaker as the wake phrase. Recognition only produces a question submission; it cannot invoke the AI provider or authorize speech output.

The portable runtime also accepts local Vosk result bytes through `vosk_question`.
It requires a 128-value speaker embedding, at least 100 speaker frames, a known
speaker with cosine similarity of at least 0.8 and a 0.1 margin over the next
speaker. Every recognized word must have confidence of at least 0.7 and match the
reported text. Malformed, unknown or ambiguous speech cancels a pending wake-only
session. Only the resulting question command leaves this boundary; embeddings
and audio are not included. This parser is shared native support, not a microphone
or speech-engine binding. The application must still supply a trusted local engine
and authenticated enrollment/settings snapshots.

There is no claim of always-on/background phone listening. Background support needs a separate platform implementation and physical verification. The existing Linux adapter remains an integration path requiring deployment work; it is not proof that phone or Pi hardware is secured. Track remaining implementation and bench evidence in swavan/vulture#118 and draft PR swavan/vulture#119.

## Optional encrypted remote approvals

The `remote-relay` feature adds an outbound native gRPC connection from the local
hub to an administrator-pinned HTTPS Vulture origin. It is disabled unless
`FAMBUDDY_RELAY_ORIGIN` is configured. Fresh Linux provisioning accepts
`--relay-origin https://vulture.example`; this pins its resolved addresses in the
hub firewall and hosts file. Runtime DNS remains disabled. Address changes require
a reviewed administrative update. The capture process receives no relay access.

Legacy setup runs inside Vulture while the phone can reach the local hub over
verified TLS. Registered one-use-code setup uses the public registry instead. The authenticated Vulture parent creates a relay channel. The paired local
phone and device establish a two-member MLS group, pinning both identities and
the channel, local household and device. The existing OpenMLS engine owns the
cryptography. Browser state uses its encrypted IndexedDB vault; device state and
the relay credential remain in SQLCipher. State transitions commit before sending
ciphertext or dispatching decrypted commands. The cloud session credential and
device relay capability are distinct from the local parent credential, which is
only sent inside authenticated ciphertext.

Every encrypted command has an identifier and a 30-second expiry. The device
rejects MLS replay, repeated identifiers, wrong peers and wrong bindings before
dispatch. Five seconds of clock skew is tolerated; clocks need synchronization.
Remote commands then enter the same local workflow as LAN commands. Exact question
approval and exact answer approval remain separate. The relay cannot authorize
AI dispatch or playback. Camera images and raw recordings do not use this path.

The relay stores channel ownership, a hashed device capability and creation time
in the existing Vulture PostgreSQL database. This does not install PostgreSQL on
the device. Legacy channels expire after 24 hours; their local phone pairing
expiry can end access sooner. Confirmed registered channels remain durable until
revoked. Each registered device supports eight parent endpoints; legacy owners
have at most eight active channels. Account deletion cascades to channel metadata.
Forwarding uses bounded memory queues, at most 256 listeners and 128 KiB encrypted
envelopes. Ciphertext is not persisted or logged. The relay can observe endpoint
addresses, timing, sizes and channel ownership. It can interrupt delivery, but it
cannot read or forge approved content without compromising a paired endpoint.

Run this relay on **one Vulture server process**. Its in-memory broker does not
forward between replicas. A reconnect produces a server event that reestablishes
the encrypted dashboard subscription; it never retries an approval or announcement.
Ambiguous submissions require checking device status before issuing a new command.
Home-network operation remains independent of relay availability. Registered
devices support remote WebRTC audio and parent-enabled live video through the
shared platform TURN configuration and encrypted relay signaling.

For legacy setup, disabling remote access revokes the public channel first, then removes local state
when the device is reachable. Failed enrollment attempts use best-effort revocation;
network failures can leave unusable metadata until expiry. Losing browser session
metadata requires local setup again. Existing browser vault cleanup and local
pairing/device expiry govern private state; revoked channels cannot deliver content.

Software evidence includes real MLS tamper/replay tests, SQLCipher restart tests,
both approval gates through encrypted requests, browser disconnect tests, bounded
forwarding tests and a disposable PostgreSQL test for capacity, ownership, expiry
and account deletion. Run the latter with
its upstream integration suite in the Vulture checkout against the local development
PostgreSQL container. Production relay deployment and physical phone tests remain
separate acceptance requirements.

### Homework away from home

A paired parent may ask the bound device for homework through the relay: an encrypted
request with `homework` (`device`, `subject`, `topic`, optional `context` and `grade`,
`question_count`) and, as its command, a `list` of the bound family. The hub checks the
parent and binding as for any remote command, then writes the draft exactly like
`GenerateHomework` on the home network (licensed, healthy model, never queued, never
stored, spoken or shown on the device). Writing runs beside the channel loop, which
keeps checking revocation, and its reply `{"request", "homework"}` (or `"error"`) is
published only while the channel still serves. One draft is written at a time per
channel; a second request is told to try again. Unknown fields are refused, and a
homework request never runs as an ordinary command.

### Shared platform media configuration (PR swavan/vulture#124)

FamBuddy's registry uses the existing family-call TURN credential issuer and
`VULTURE_TURN_URLS` / `VULTURE_TURN_SECRET`. It returns only `turn:` and `turns:`
URLs to the device adapter; the platform's STUN-only URL remains available to
family calls. No second TURN service or device-held shared secret is required.

For the Linux upgrade, pass `--relay-origin` with the existing Vulture HTTPS
origin and repeat `--turn-url` for the platform's TURN URLs. Provisioning resolves
only public addresses, pins hostnames, and grants the media account only the
selected destination addresses, ports and transports. The capture account retains
its blanket network denial. Refresh provisioning after endpoint DNS changes.

The Pi's `FAMBUDDY_TURN_URLS` and agent `turn_urls` must include every TURN URL
returned by the registry, including fallback URLs. A valid parent can otherwise
receive a generic access-denied error when the device rejects an unlisted media
endpoint. Compare the non-secret URL lists before a live test; do not copy the
platform's shared TURN secret onto the Pi.

After a muted upgrade, capture and the physical indicator remain stopped.
Enabling listening in the parent UI changes consent; it does not start systemd
services. When the parent is ready to resume the hardware test, explicitly run:

```sh
sudo systemctl start fambuddy-indicator.service fambuddy-capture.service
systemctl is-active fambuddy-indicator.service fambuddy-capture.service
```

Then enable listening, opt in to camera access if needed, and start one live
session. End live talk before starting live view (or vice versa). Confirm moving
camera frames and sound; successful signaling alone does not prove media capture
or playback. Keep capture stopped when the parent has not authorized resumption.

Select the existing V4L2 camera with `--camera-device /dev/videoN` after identifying
the capture node on the device. The prerequisite installer includes FFmpeg and
V4L2 tools. The upgrade preserves capture settings, adds access only to that node,
and includes camera configuration and systemd overrides in rollback. It does not
start capture or enable camera consent. Parent settings and an explicit authorized
live-view session remain necessary.

Rust media and deployment tests validate endpoint restrictions and opt-in camera
configuration; upgrade failure tests prove camera settings and unit overrides
roll back with the existing identity. `platform_turn_relay_only_native_audio_and_video` is opt-in: point
`FAMBUDDY_TEST_TURN_FILE` at a mode-0600 JSON RTCIceServer object containing fresh,
short-lived credentials. It exchanges synthetic audio and video using relay-only
remote SDP and never opens hardware. This proves TURN media connectivity from the
test host, not physical device behavior or connectivity from two outside networks.
Remove the temporary credential file after testing; never commit credentials.

### Registered enrollment recovery

The one-use-code flow binds the family registry entry, parent endpoint, device and
pinned relay origin. Native discovery and QR onboarding are follow-up issue swavan/vulture#125;
code entry remains the supported bootstrap for this release.

The device stores pending enrollment associations in SQLCipher. Invitation expiry
alone cannot revoke an accepted pairing: the parent may have confirmed while the
device was disconnected. The device queries authenticated channel status using
its channel credential before connecting and during connection revalidation.
Confirmed status removes the temporary bootstrap secret while preserving the
endpoint grant. Explicit revoked status uses the same local logout path to remove
relay authority and active media sessions. Network failures, unknown capabilities
and unsupported status responses never authorize destructive cleanup.

The server retains the channel ID and credential hash as a revocation receipt for
registered channels deleted by expiry, parent revocation or account removal. It
retains no enrollment content or plaintext credential in this receipt. Revoked
channel IDs cannot be reused. Legacy expiring channels do not create receipts.
These additive tables preserve rollback compatibility; rolling back the server
suspends reconciliation on updated devices until the status API returns.
