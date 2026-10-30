#!/bin/sh
# Install host prerequisites only. This does not enable capture or start FamBuddy.
set -eu
if [ "$(id -u)" -ne 0 ]; then
  echo 'Run this script with sudo on the Linux host.' >&2
  exit 1
fi
apt-get update
# libatomic1: the bundled libvosk.so needs it.
apt-get install -y iproute2 espeak-ng alsa-utils ffmpeg libopus0 libatomic1 v4l-utils build-essential cmake pkg-config libssl-dev nftables curl ca-certificates openssl
for account in fambuddy-hub fambuddy-agent fambuddy-capture; do
  if ! id "$account" >/dev/null 2>&1; then
    useradd --system --user-group --home-dir /var/lib/fambuddy --shell /usr/sbin/nologin "$account"
  fi
done
if ! getent group fambuddy-ipc >/dev/null; then groupadd --system fambuddy-ipc; fi
usermod -a -G fambuddy-ipc,audio fambuddy-agent
usermod -a -G fambuddy-ipc,audio fambuddy-capture
install -d -m 0755 /opt/fambuddy
install -d -m 0755 -o root -g root /etc/fambuddy
install -d -m 0700 -o fambuddy-hub -g fambuddy-hub /etc/fambuddy/hub /var/lib/fambuddy/hub
install -d -m 0700 -o fambuddy-agent -g fambuddy-agent /etc/fambuddy/agent
install -d -m 0755 /opt/fambuddy/models
echo 'Prerequisites installed. FamBuddy remains stopped and unconfigured.'
