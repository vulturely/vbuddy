# Headless Buddies and Buddy-to-Buddy help (design)

Status: **proposal, not implemented.** This page is the design to review before any
code. Nothing here changes how a FamBuddy behaves today.

## Goal

A family may have more than one Buddy, and not every Buddy has to be the voice
robot. A **headless Buddy** is the same hub (`fambuddy-hub`) running as a
background service on a stronger machine (a second Pi 5 with 8 GB, an idle
Linux PC, a Mac or a Windows PC) with no microphone, speaker, screen or camera. It has no Buddy app
on a screen; it only offers what it can do, such as a bigger model or reading a
worksheet photo.

Buddies in one home find each other, tell each other what they can do, and ask
each other for help:

- The kitchen Buddy (Pi, 4 GB, small model) asks the headless Buddy (8 GB, bigger
  model) to answer a hard question or write homework.
- A Buddy asks the headless Buddy to read a photographed worksheet (vision/OCR)
  so homework import works whatever the page layout.

The shape follows Google's Agent2Agent (A2A) ideas, an **agent card** that
lists skills and a **task** with a status and a result, carried over the
FamBuddy gRPC transport that is already secured. A standard A2A endpoint can
come later (see [Phases](#phases)).

## Roles

| Role | Runs | Has | Installed as |
| --- | --- | --- | --- |
| **Buddy** (today) | `fambuddy-hub` + `fambuddy-agent` + capture | Voice, speaker, optional screen and camera, optional on-device AI | Pi installer (systemd) |
| **Headless Buddy** (new) | `fambuddy-hub` (+ `fambuddy-ai` model server) only | Skills only: on-device AI, vision reading, homework writing | Linux (x86_64, arm64): systemd; macOS: launchd daemon; Windows (x86_64): Windows service |

A headless Buddy installs no agent, capture process, audio or display units, and
it has no microphone or camera access at all, so it cannot claim those skills.
In the parent app it appears in the family's Buddies list as a **Sibling**: AI
settings, license, skills and status, with no Talk, Camera, Screen or Voices
cards.

The hub is already platform-neutral (see
[architecture](fambuddy-architecture.md#feature-and-target-isolation)): the
headless role is the `server` feature without the `device-*` features, plus a
model server and a role flag (`FAMBUDDY_ROLE=headless`) the hub reports.

## Names

Every Buddy, voice robot or headless, has its own name, which a parent gives it
and can change (`RenameBuddy`, a new parent command). The parent app asks for
the name when a Buddy is paired, suggesting the device's host name. A name is
1 to 40 characters, with no control characters, and is unique in the family,
case-insensitively, so "Atlas" and "atlas" cannot both exist.

The name is shown everywhere a Buddy is chosen or mentioned: the Buddies list,
the Connect Buddies picker, the agent card, and an answer's source ("Answered by
Atlas"). The certificate fingerprint, not the name, is the identity; renaming
never changes which Buddy is trusted. A name is display text only and is never
put into a prompt or a command.

## Platforms

The hub is Rust with no Linux-only code outside the deployment and device
adapters, and llama.cpp builds for every platform below, so the headless role
needs only a service wrapper and an installer per platform:

| Platform | Service | Sandbox | Firewall for the peer port | Secrets at rest |
| --- | --- | --- | --- | --- |
| Linux (x86_64, arm64) | systemd unit, own system user | systemd hardening (as the Pi hub today) | nftables, home network allow list | SQLCipher key in a root-only file (as today) |
| macOS (arm64) | launchd daemon, own user | `sandbox-exec` profile, no access to user files | `pf` anchor, home network allow list | SQLCipher key in the System keychain |
| Windows (x86_64) | Windows service (`windows-service` crate), virtual service account | Service SID with restricted token; data folder ACL for that SID only | Windows Defender Firewall rule, home network allow list, Private profile only | SQLCipher key protected with DPAPI (machine scope + service SID) |

Each platform gets the same signed release and update rules as the Pi
([signed updates](updates.md)); an installer that cannot set up the firewall
rule refuses to start the peer port.

## How Buddies meet: pairing, not discovery

Trust comes only from a parent introducing two Buddies. Finding a Buddy on the
network never makes it trusted.

1. The parent has already paired each Buddy with the app and confirmed each
   one's certificate fingerprint ([pairing](fambuddy-architecture.md#parent-app-pairing-and-the-hub-certificate)).
2. In the app, the parent chooses **Connect Buddies** and picks two of them.
   The app (it holds both pinned certificates) sends each Buddy, over its own
   pinned connection, the other's certificate fingerprint and a fresh one-time
   peer secret (`ConnectPeer`, a new parent command).
3. Each Buddy issues the other a **peer client certificate** from its own
   authority, exchanged on the first peer connection, which is
   authenticated by the pinned server certificate plus the one-time secret. From then on every
   peer call is mutual TLS with both certificates pinned.
4. **Disconnect** (`DisconnectPeer`) on either side, or removing a Buddy from
   the family, deletes the peer certificate. Calls stop at once.

Discovery is only for finding the address. Each Buddy announces
`_fambuddy-peer._tcp` over mDNS on the home network with its certificate
fingerprint. A peer is used only when the fingerprint matches a connected peer.
Addresses may change (DHCP), and identity never depends on them.

## Agent card

Each Buddy serves a signed card to its connected peers (`GetCard`) and refreshes
it when something changes:

```text
id            stable device id (certificate fingerprint)
name          "Atlas" (the name a parent gave it)
role          BUDDY | HEADLESS
version       release version
skills[]      id, model, limits (input bytes, image size, time budget)
licensed      the license features in effect (checked again on every task)
busy          whether a model turn is running now
```

Initial skills:

| Skill id | Does | Needs on that Buddy |
| --- | --- | --- |
| `answer.text` | Answers a question with its on-device model | `fambuddy.on_device_ai` |
| `homework.write` | Writes homework (the existing `GenerateHomework` schema and arithmetic checks) | `fambuddy.on_device_ai` |
| `page.read` | Reads a page photo into structured text (vision model, Tesseract fallback) | `fambuddy.on_device_ai` |

The card lists no cloud skills. A Buddy never offers its cloud provider to a
peer (see [rules](#rules-that-do-not-change)).

## Tasks

A new `peer.proto` (`FamBuddyPeerService`, hub-to-hub only, so it does not
change `gateway.proto`) carries the A2A task shape:

```text
SendTask(skill, input, data_class, origin)  -> task id
WatchTask(task id)                           -> SUBMITTED, WORKING, COMPLETED(result) | FAILED | REJECTED
CancelTask(task id)
```

- `data_class` is `CHILD` or `PARENT`, set by the asking Buddy from who asked
  (`domain::policy::is_child_request`).
- `origin` names the asking Buddy and turn, for the sibling's own audit counts
  only (no content is logged).
- A busy sibling **rejects** at once (the existing `try_acquire`; it never
  queues). The asking Buddy then tries the next peer or itself.

### Choosing who helps

For a question or homework the asking Buddy picks, in order:

1. a connected, idle peer whose card has the skill with a stronger model,
2. its own on-device AI,
3. for a **parent's** request only, the cloud as the AI mode allows.

The same order as Homework's "Buddy first, then cloud" today, with peers added
in front. A peer that fails or times out counts as no answer, and the next step
runs.

## Rules that do not change

- **A child's question never reaches the cloud.** A `CHILD` task may only be
  answered by the peer's on-device model, and the peer must not send it on
  to its own cloud provider. When no Buddy can answer, the asking Buddy says
  the fixed sentence ("I am unable to find an answer, please reach out to your
  parent for help.") and a parent decides, as today.
- **Home network only.** Peer calls are allowed only from the home networks in
  each Buddy's firewall allow list, on a separate peer port. They never go
  through the Vulture relay, so a peer is never reachable from outside the
  home.
- **One hop.** A peer never delegates a task further.
- **Approval stays where the question was asked.** The sibling returns text.
  The asking Buddy records it as a pending answer (`answered_by: PEER`, naming
  the sibling) and a parent still approves it before it is spoken. A headless sibling has
  no speaker and speaks nothing.
- **Nothing kept.** A sibling holds a task's input and result in memory only
  until it is collected or expires (60 s), and writes neither to disk or logs.
- **Each Buddy's own license.** A sibling performs only what its own license
  allows. Asking a peer does not unlock a feature on the asking Buddy.
- **Limits.** The same request and response size limits as the gateway, plus a
  per-peer rate limit, so a broken or compromised peer cannot flood a sibling.

## Threat notes

| Threat | Answer |
| --- | --- |
| A device on the LAN pretends to be a Buddy | Mutual TLS with pinned certificates from a parent-made introduction; mDNS is only an address hint |
| A stolen or retired Buddy | Parent disconnects it or removes it from the family; its peer certificate is deleted on every Buddy |
| A compromised sibling returns harmful text | Every answer still needs a parent's approval before it is spoken |
| A compromised Buddy sends child data to the cloud through a sibling | Siblings refuse to use cloud for any task; the card has no cloud skill |
| Reaching a sibling from outside the home | Peer port is LAN allow list only and never relayed |
| Flooding a sibling | Busy means reject, per-peer rate limit, size limits |

## Phases

Each phase is its own PR with tests and docs.

1. **Headless role on Linux.** Installer `--role headless` (no agent, capture,
   audio or display units; model chosen by available memory). The hub reports
   its role, and the parent app shows a Sibling card.
2. **Connect Buddies.** `ConnectPeer` and `DisconnectPeer`, peer certificates,
   the peer port in the firewall, mDNS announcement, and `GetCard`.
3. **Delegated answers and homework.** `answer.text` and `homework.write` with
   the choosing order and fallbacks; `answered_by: PEER` in the app.
4. **Page reading.** `page.read` with a vision model on the sibling, used by
   homework import and "read this".
5. **macOS and Windows background services.** A launchd daemon and a Windows
   service build of the headless role, with the platform firewall and secret
   storage above.
6. **Optional standard A2A endpoint.** The same cards and tasks as A2A
   JSON-RPC, off by default, for agents a parent explicitly connects.

## Decisions

- A headless Buddy is called a **Sibling** in the app.
- A Sibling uses the existing `fambuddy.on_device_ai` license; there is no new
  license feature.
- Machines used for CI are not Siblings: they run CI only.

## Open questions

- Which vision model fits `page.read` on the chosen hardware (measured like the
  [local AI benchmark](local-ai-benchmark.md)).
