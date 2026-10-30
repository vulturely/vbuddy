#!/usr/bin/env bash
# Turn the Buddy screen on (or, with --off, off) on an installed FamBuddy. Kept so
# existing commands keep working; the Rust device service does the work
# (docs/buddy-display.md): cage kiosk, the screen-only buddyscreen login on tty1, the
# agent's display settings and, when NetworkManager manages Wi-Fi, the agent's Wi-Fi
# rule. The one-command installer (fambuddy-pi.sh) does this itself when a screen is
# connected.
set -euo pipefail
[[ "$(id -u)" == 0 ]] || {
  echo 'Run with sudo.' >&2
  exit 1
}
device=/opt/fambuddy/bin/fambuddy-device
test -x "$device" || {
  echo 'Install or upgrade FamBuddy first.' >&2
  exit 1
}
case "${1:---on}" in
  --on | --off) exec "$device" screen "${1:---on}" ;;
  *)
    echo 'Usage: setup-raspberry-pi-display.sh [--on|--off]' >&2
    exit 2
    ;;
esac
