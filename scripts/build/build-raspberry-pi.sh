#!/usr/bin/env bash
# Export a native deployment archive; Docker is a build tool, not the Pi host.
set -euo pipefail
cd "$(dirname "$0")/../.."
if (($# > 1)); then
  echo 'Usage: build-raspberry-pi.sh [output-directory]' >&2
  exit 2
fi
destination=${1:-target/raspberry-pi}
revision=$(git rev-parse HEAD)
epoch=$(git show -s --format=%ct HEAD)
# CI sets the release tag; the archive records it as VERSION for the signed updater.
release_version=${VBUDDY_RELEASE_VERSION:-}
[[ -z "$release_version" || "$release_version" =~ ^v[0-9][A-Za-z0-9.+_-]*$ ]] || {
  echo 'Invalid VBUDDY_RELEASE_VERSION.' >&2
  exit 2
}
# A development Swavan's FamBuddy public key, so local builds accept its licenses.
# Releases never carry one. See docs/licensing.md.
dev_license_key=${VBUDDY_DEV_LICENSE_KEY:-}
if [[ -n "$dev_license_key" && -n "$release_version" ]]; then
  echo 'VBUDDY_DEV_LICENSE_KEY is for local builds; refusing it in a release.' >&2
  exit 2
fi
state=clean
if [[ -n "$(git status --porcelain --untracked-files=normal)" ]]; then state=dirty; fi
# VBUDDY_BUILD_NETWORK=host works around Docker hosts whose default bridge network is broken.
network=()
if [[ -n "${VBUDDY_BUILD_NETWORK:-}" ]]; then network=(--network "$VBUDDY_BUILD_NETWORK"); fi
docker buildx build ${network[@]+"${network[@]}"} --platform linux/arm64 \
  --file devices/fambuddy/raspberry-pi/build/Dockerfile --target export \
  --build-arg "SOURCE_REVISION=$revision" --build-arg "SOURCE_STATE=$state" \
  --build-arg "RELEASE_VERSION=$release_version" \
  --build-arg "DEV_LICENSE_KEY=$dev_license_key" \
  --build-arg "SOURCE_DATE_EPOCH=$epoch" --output "type=local,dest=$destination" .
if command -v sha256sum >/dev/null; then
  (cd "$destination" && sha256sum --check SHA256SUMS)
else
  (cd "$destination" && shasum -a 256 --check SHA256SUMS)
fi
# The archive is self-contained: the native speech libraries and the on-device AI server
# builds must be inside.
tar -tzf "$destination/vbuddy-raspberry-pi-aarch64.tar.gz" ./target/native/lib/libpiper.so ./target/native/lib/libvosk.so \
  ./target/native/libexec/llama-server ./target/native/libexec/llama-server-dotprod >/dev/null
