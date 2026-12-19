#!/usr/bin/env bash
# Build only the reviewed ARM64 native speech bundle (libpiper, libvosk, ONNX Runtime
# and espeak-ng data) with Docker, following docs/platform-build-deploy.md. Release
# archives already include it (the `native` stage of the Pi Dockerfile); use this to
# inspect the bundle or to stage it into a source build's target/native.
set -euo pipefail
cd "$(dirname "$0")/../.."
if (($# > 1)); then
  echo 'Usage: build-native-sdk.sh [output-directory]' >&2
  exit 2
fi
destination=${1:-target/native-sdk}
network=()
if [[ -n "${VBUDDY_BUILD_NETWORK:-}" ]]; then network=(--network "$VBUDDY_BUILD_NETWORK"); fi
# Bash 3.2 (macOS) treats "${network[@]}" as unbound when the array is empty.
docker buildx build ${network[@]+"${network[@]}"} --platform linux/arm64 \
  --file devices/fambuddy/raspberry-pi/build/Dockerfile --target native-export \
  --output "type=local,dest=$destination" .
for library in libpiper.so libvosk.so; do
  test -f "$destination/lib/$library" || {
    echo "Missing $library" >&2
    exit 1
  }
done
