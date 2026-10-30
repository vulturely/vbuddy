#!/usr/bin/env bash
# Provision native integration-test dependencies on the Linux CI runner.
set -euo pipefail
if command -v ffmpeg >/dev/null && command -v arecord >/dev/null &&
  command -v aplay >/dev/null && ldconfig -p | grep 'libopus.so.0' >/dev/null; then
  exit 0
fi
command -v apt-get >/dev/null || {
  echo 'Install FFmpeg, ALSA tools and libopus.so.0 on this Linux runner.' >&2
  exit 1
}
administrator=()
if ((EUID != 0)); then
  administrator=(sudo -n)
fi
"${administrator[@]}" apt-get update
"${administrator[@]}" apt-get install -y --no-install-recommends ffmpeg alsa-utils libopus0
