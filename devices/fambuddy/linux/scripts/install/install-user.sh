#!/bin/sh
# Build native binaries and explicitly download pinned offline models; capture stays off.
set -eu
repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../../../../.." && pwd)
cd "$repo"
command -v cargo >/dev/null 2>&1 || {
  echo 'Install the official stable Rust toolchain first.' >&2
  exit 1
}
cargo build --locked --release -p fambuddy --features server,remote-relay --bin fambuddy-hub
cargo build --locked --release -p fambuddy-device --features linux
./target/release/fambuddy-device voice-model --download --directory "$repo/models/voice"
echo 'Native binaries built. Install native libvosk/libpiper and reviewed system units separately; capture is not running.'
