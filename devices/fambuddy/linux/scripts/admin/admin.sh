#!/bin/sh
# Local administrator only; never pass private keys or provider credentials as arguments.
set -eu
[ "$(id -u)" -eq 0 ] || {
  echo 'Run with sudo.' >&2
  exit 1
}
case "${1:-}" in
  pair-phone | pair-relay | revoke-phones) [ "$#" -eq 1 ] ;;
  *)
    echo 'Use pair-phone, pair-relay or revoke-phones.' >&2
    exit 1
    ;;
esac
set -a
# This file exists only on the installed device.
# shellcheck source=/dev/null
. /etc/fambuddy/hub.env
set +a
exec runuser -u fambuddy-hub -- /opt/fambuddy/bin/fambuddy-hub "$@"
