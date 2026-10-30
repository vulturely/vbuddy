#!/usr/bin/env bash
# Device checks use the same native gate as the rest of the workspace.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
cargo clippy -p fambuddy-device --all-features --all-targets -- -D warnings
cargo test -p fambuddy-device --all-features
cargo build --release -p fambuddy-device --all-features
