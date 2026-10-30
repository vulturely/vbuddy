#!/usr/bin/env bash
# Create the Ed25519 key that signs Buddy releases (docs/updates.md). Prints the
# private key for the VBUDDY_RELEASE_SIGNING_KEY repository secret and the public key
# to build into the device. Nothing is written to the repository; the private key only
# exists in a temporary directory that is removed on exit. Needs OpenSSL 3.
set -euo pipefail
if (($# != 0)); then
  echo 'Usage: generate-signing-key.sh' >&2
  exit 2
fi
umask 077
work=$(mktemp -d "${TMPDIR:-/tmp}/vbuddy-key.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
openssl genpkey -algorithm ed25519 -out "$work/key.pem"
# The raw 32-byte public key is the last 32 bytes of its DER encoding.
public=$(openssl pkey -in "$work/key.pem" -pubout -outform DER | tail -c 32 | base64)
cat <<EOF
Release signing key created. Treat the private key like a password.

1. Store this whole block, including the BEGIN and END lines, as the GitHub Actions
   repository secret VBUDDY_RELEASE_SIGNING_KEY (Settings > Secrets and variables >
   Actions > New repository secret). Keep an offline backup; do not commit it.

$(cat "$work/key.pem")

2. Build this public key into the device: in
   crates/fambuddy-device/src/domain/update.rs set

   pub const RELEASE_PUBLIC_KEY: &str = "$public";

   then release that change. Devices running a build with a different key (or the
   placeholder) refuse releases signed by this one.
EOF
