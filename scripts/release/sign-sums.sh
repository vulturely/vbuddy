#!/usr/bin/env bash
# Sign a release's SHA256SUMS for the device updater (docs/updates.md). The signature
# is Ed25519 over "vbuddy-release <tag>\n" followed by the SHA256SUMS bytes, so it is
# only valid for this tag. The private key comes from VBUDDY_RELEASE_SIGNING_KEY
# (PKCS#8 PEM, as printed by generate-signing-key.sh), never from arguments or files.
# Needs OpenSSL 3.
set -euo pipefail
if (($# != 3)); then
  echo 'Usage: VBUDDY_RELEASE_SIGNING_KEY=... sign-sums.sh vTAG SHA256SUMS SHA256SUMS.sig' >&2
  exit 2
fi
tag=$1 sums=$2 output=$3
# Devices install only numeric release tags (v1 to v1.2.3.4).
[[ "$tag" =~ ^v[0-9]{1,9}(\.[0-9]{1,9}){0,3}$ ]] || {
  echo "Release tag $tag is not a numeric release version; devices could not install it." >&2
  exit 1
}
[[ -n "${VBUDDY_RELEASE_SIGNING_KEY:-}" ]] || {
  echo 'VBUDDY_RELEASE_SIGNING_KEY is not set; refusing to sign.' >&2
  exit 1
}
[[ -f "$sums" ]] || {
  echo "Missing $sums." >&2
  exit 1
}
umask 077
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/vbuddy-sign.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
printf '%s\n' "$VBUDDY_RELEASE_SIGNING_KEY" >"$work/key.pem"
{
  printf 'vbuddy-release %s\n' "$tag"
  cat -- "$sums"
} >"$work/message"
openssl pkeyutl -sign -rawin -inkey "$work/key.pem" -in "$work/message" -out "$work/signature"
[[ "$(wc -c <"$work/signature")" -eq 64 ]] || {
  echo 'Unexpected signature size; is the key an Ed25519 key?' >&2
  exit 1
}
# Check the signature with the public half before publishing it.
openssl pkey -in "$work/key.pem" -pubout -out "$work/public.pem"
openssl pkeyutl -verify -rawin -pubin -inkey "$work/public.pem" \
  -in "$work/message" -sigfile "$work/signature" >/dev/null
public=$(openssl pkey -pubin -in "$work/public.pem" -outform DER | tail -c 32 | base64)
cp -- "$work/signature" "$output"
echo "Signed $sums for $tag. Release public key: $public"
