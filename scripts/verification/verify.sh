#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo run --locked -p fambuddy-quality -- coding-rules
cargo test --locked -p fambuddy-quality
pnpm display:check
pnpm display:test
pnpm display:build
while IFS= read -r -d '' script; do
  bash -n "$script"
done < <(find scripts devices -type f -name '*.sh' -print0)
buf lint crates/fambuddy/proto
buf lint contracts/vulture-server
buf format crates/fambuddy/proto --diff --exit-code
buf format contracts/vulture-server --diff --exit-code
manifest=crates/fambuddy/Cargo.toml
cargo clippy --manifest-path "$manifest" --no-default-features -- -D warnings
for feature in application grpc grpc-api storage-sqlcipher provider-http remote-relay device-android device-ios device-linux; do
  cargo clippy --manifest-path "$manifest" --no-default-features --features "$feature" -- -D warnings
done
for feature in linux android ios; do
  cargo clippy -p fambuddy-device --no-default-features --features "$feature" --all-targets -- -D warnings
done
cargo clippy --workspace --all-features --all-targets -- -D warnings
cargo build --release -p fambuddy --features server,remote-relay --bin fambuddy-hub
cargo build --release -p fambuddy-device --all-features
manifest=crates/fambud-simulator/Cargo.toml
cargo fmt --all -- --check
cargo clippy --manifest-path "$manifest" --all-targets -- -D warnings
cargo test --workspace --all-features
cargo build --release --manifest-path "$manifest"
