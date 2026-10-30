# Coding guide

`AGENTS.md` is mandatory. Implement backend, device, CLI and quality tooling in Rust, with Rust tests. Do not add interpreter implementations, generated interpreter clients, virtual environments or interpreter-based hooks. Existing code is not permission to make a language exception. Svelte/TypeScript is limited to screen presentation and minimal transport to Rust services; shell scripts only orchestrate native tools.

## Ownership and dependencies

Presentation and transport parse inputs, frame messages and render service results. Services own authorization, limits, expiry, state transitions and workflows. Services consume repository and platform interfaces. Repositories own all persistent files, database queries, atomic writes, private modes, staging and rollback. Domain types and policy have no platform I/O. Composition roots construct dependencies; views never access storage directly.

| Component | Modules |
| --- | --- |
| Gateway | `crates/fambuddy/src/{domain,protocol,application,api,storage,server,device}` |
| Device | `crates/fambuddy-device/src/{domain,application/{ports,services},repositories,adapters,cli}` |
| Device integration tests | `crates/fambuddy-device/tests`; portable unit tests under `src/tests` |
| Simulator | `crates/fambud-simulator/src/{domain,application,storage,cli}` |
| Native quality tools | `crates/fambuddy-quality/src/{domain,application,repositories,cli,tests}` |
| Screen | `apps/device-display/src/modules/buddy/{domain,ports,services,repositories,views}`; transport only, no backend policy |
| Shell orchestration | `scripts/{setup,verification}`, device `scripts/verification`, Linux `scripts/{install,admin}` |

Use real responsibility-owned modules rather than filename suffixes or flat collections. Root files contain module exports, composition entry points or tool configuration. Keep module initialization free of hardware/network/storage side effects.

## Platform gates

Every OS-specific implementation, dependency, import and test must have matching Cargo feature and target gates. For example, the native Linux host is included only with `#[cfg(all(feature = "linux", target_os = "linux"))]`; Linux dependencies also live under target-specific Cargo dependency tables. Shared Rust services remain portable. Generic Unix repository operations use explicit `#[cfg(unix)]` gates and an explicit failure on unsupported targets.

Android and iOS compile the portable runtime and application interfaces with their own features. A host `--all-features` build must not activate a foreign OS adapter. Native microphone/camera/UI/audio permissions require actual target adapters and device tests; feature compilation alone is not hardware support. Do not add fake implementations or report unsupported hardware as working.

## Behavior and security

Keep authorization checks and related writes in one transaction. Preserve encrypted SQLCipher data, credential formats, protobuf contracts, one-shot playback claims and cancellation/revocation ordering. Commit approval consumption before dispatch. No unapproved answer may reach speech or the display.

Preserve mute-first startup, enrolled-speaker matching, confidence/ambiguity limits, wake-word ownership, same-speaker follow-up, stale-authority rejection and audio exclusion. Capture must stop while local speech holds the exclusive lease. Surviving native audio children retain the lease until exit. No raw audio, transcripts, credentials, SDP or provider errors in logs or persistent diagnostics.

Linux native adapters own ALSA subprocesses, Vosk/Piper C ABI lifetime, WebRTC/Opus/VP8, Unix peer credentials and physical indicator I/O. They do not own parent approval policy. Native libraries are reviewed deployment artifacts; no runtime installation or interpreter fallback. Device model downloads occur only through explicit administrator commands with pinned checksums and bounded safe archive extraction.

Upgrade ordering remains preflight, stop, stage/swap, apply, restart, verify and rollback. Preserve CA, keys, device identity and database; never regenerate them during an upgrade. Optional capture/indicator services remain stopped unless explicitly enabled by the administrator. An enabled screen requires its built assets before downtime. Native library/share assets stage with the binary and roll back together.

## Code quality

Remove unused implementations. Do not add `allow(dead_code)`, `allow(unused)`, blanket warning suppressions or argument-count suppressions. Rust workspace lints deny dead code and forbid excessive arguments. Seven inputs is a ceiling, not a target: use cohesive typed inputs and separate responsibilities. Keep unsafe native ABI blocks narrow, document pointer/lifetime/layout safety, and test ownership and partial-failure cleanup.

## Verification

Run `pnpm lint` and `pnpm verify` on final changes. The native Git hook checks the working tree without rewriting or staging files. Verification includes the native coding-rule checker, protobuf lint/format, isolated and combined Rust features, Rust/TypeScript tests, strict frontend checks and production builds.

Run `pnpm verify:coverage` for changed feature implementation and quality tools. Every scoped Rust production file must reach at least 90% lines and regions; every instrumented screen file must reach 90% lines/branches/functions/statements. Add replacement/new production files to the committed scope. Do not shrink scope, exclude production paths or lower thresholds to hide missing tests. Stable LLVM regions are not branch coverage.

Run `pnpm verify:mobile` for portable/platform boundary changes, and native Linux tests for Linux adapters. Test real transport framing, TLS trust, peer identity, timeouts, bounds, failure cleanup, private file modes and rollback. ABI fixtures prove Rust/native plumbing, not speech quality or physical device behavior. Record exact results, warnings and service/hardware-dependent skips in the PR.

The Rust coding-rule checker rejects owned interpreter source, flat implementations, dead-code/argument-count suppressions and concrete storage access in service/API layers. Source checks complement behavior tests and independent review; they cannot prove authorization or transaction correctness.
