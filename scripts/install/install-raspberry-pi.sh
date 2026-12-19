#!/usr/bin/env bash
# Older entry point, kept so existing commands keep working. It runs fambuddy-pi.sh
# (docs/platform-build-deploy.md#install-on-any-raspberry-pi), which detects whether
# to install or upgrade and uses the native speech libraries inside the release, so
# the mode only documents intent and a native-bundle argument is ignored.
set -euo pipefail
if (($# < 2)) || [[ "$1" == --help ]]; then
  echo 'Usage: install-raspberry-pi.sh install|upgrade latest|vVERSION|/path/to/local-build [/path/to/native-bundle (ignored)] [options]'
  echo 'Prefer: curl -fsSL https://github.com/vulturely/vbuddy/releases/latest/download/fambuddy-pi.sh | sudo bash -s -- [options]'
  exit 2
fi
mode=$1 version=$2
shift 2
[[ "$mode" == install || "$mode" == upgrade ]] || {
  echo 'Choose install or upgrade.' >&2
  exit 2
}
if (($#)) && [[ "$1" != --* ]]; then
  echo "Note: releases now include the native speech libraries; ignoring $1." >&2
  shift
fi
source=()
if [[ -d "$version" ]]; then
  source=(--local "$version")
elif [[ "$version" != latest ]]; then
  source=(--version "$version")
fi
here=
if [[ -n "${BASH_SOURCE[0]:-}" && -f "${BASH_SOURCE[0]}" ]]; then here=$(dirname -- "${BASH_SOURCE[0]}"); fi
if [[ -d "$version" && -f "$version/fambuddy-pi.sh" ]]; then
  installer=$version/fambuddy-pi.sh
elif [[ -n "$here" && -f "$here/fambuddy-pi.sh" ]]; then
  installer=$here/fambuddy-pi.sh
else
  base=https://github.com/vulturely/vbuddy/releases
  if [[ "$version" =~ ^v ]]; then base+="/download/$version"; else base+=/latest/download; fi
  work=$(mktemp -d "${TMPDIR:-/var/tmp}/fambuddy-bootstrap.XXXXXX")
  trap 'rm -rf -- "$work"' EXIT
  curl --fail --show-error --silent --location --proto '=https' --proto-redir '=https' --tlsv1.2 \
    --retry 3 "$base/fambuddy-pi.sh" --output "$work/fambuddy-pi.sh"
  installer=$work/fambuddy-pi.sh
fi
bash "$installer" ${source[@]+"${source[@]}"} "$@"
