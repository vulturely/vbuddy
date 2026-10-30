#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p target/coverage
# Self-hosted workspaces may retain reports from an older implementation/run.
rm -f target/coverage/*.json
command -v cargo-llvm-cov >/dev/null || {
  echo 'Install cargo-llvm-cov 0.9.1 and rustup component llvm-tools-preview first.' >&2
  exit 1
}
cargo llvm-cov --workspace --all-features --json --output-path target/coverage/rust.json
cargo run --locked -p fambuddy-quality -- coverage \
  --report target/coverage/rust.json --scope crates/fambuddy-quality/coverage-scope.json
