#!/bin/sh
# The Rust installation service owns all private files, identity, TLS and startup.
set -eu
repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../../../../.." && pwd)
exec "$repo/target/release/fambuddy-device" install-system --repo "$repo" "$@"
