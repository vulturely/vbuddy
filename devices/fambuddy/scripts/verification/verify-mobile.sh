#!/usr/bin/env bash
# Requires these Rust standard-library targets, not a running phone or simulator.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
manifest=crates/fambuddy/Cargo.toml
cargo check --manifest-path "$manifest" --no-default-features --features device-android --target aarch64-linux-android
cargo check --manifest-path "$manifest" --no-default-features --features device-ios --target aarch64-apple-ios
cargo check -p fambuddy-device --no-default-features --features android --target aarch64-linux-android
cargo check -p fambuddy-device --no-default-features --features ios --target aarch64-apple-ios
