#!/usr/bin/env bash
# Install or upgrade FamBuddy on a Raspberry Pi with one command
# (docs/platform-build-deploy.md#install-on-any-raspberry-pi):
#
#   curl -fsSL https://github.com/vulturely/vbuddy/releases/latest/download/fambuddy-pi.sh \
#     | sudo bash
#
# A new install pairs with Swavan's parent app unless `--app-origin https://<parent app>`
# names another one; an upgrade keeps the address it was installed with.
#
# This script only checks that the Pi can run FamBuddy, downloads and verifies a
# release, and hands over to the Rust installer (`fambuddy-device install-system
# --auto`), which decides install or upgrade and what the hardware gets.
#
# Exit codes: 2 usage, 3 this Pi or OS cannot run FamBuddy, 4 OS too old, 5 not root,
# 6 missing tools or disk space, 7 download or verification failed; anything else
# comes from the Rust installer.
set -euo pipefail
readonly REPOSITORY=vulturely/vbuddy
readonly ARCHIVE=vbuddy-raspberry-pi-aarch64.tar.gz
# Must equal RELEASE_PUBLIC_KEY in crates/fambuddy-device/src/domain/update.rs (a test
# checks). The placeholder means releases are not signed yet: SHA-256 only.
readonly RELEASE_KEY=2F811apTDprEuyl47sIoInjXoMdg0DclKpOWdAfDDxA=
readonly MIN_FREE_MIB=2048
# The board model; tests point this at recorded models.
model_file=${FAMBUDDY_MODEL_FILE:-/proc/device-tree/model}

usage() {
  cat <<'EOF'
Usage: fambuddy-pi.sh [--version vX.Y.Z | --local DIR] [options]

Installs FamBuddy, or upgrades the FamBuddy already on this Pi.
  --version vX.Y.Z      install that release instead of the latest
  --local DIR           install a local build (DIR holds the archive and SHA256SUMS)
  --app-origin URL      your parent app's HTTPS address; a new install without one
                        pairs with Swavan's app at https://vulture.swavan.com, and an
                        upgrade keeps the address it was installed with
  --screen, --no-screen turn the Buddy screen on or off instead of detecting it
  --redetect            on upgrade, choose speaker, microphone, camera and screen
                        again from the hardware (otherwise your settings are kept)
  --interface NAME      the network to use when several are connected
  --enable-listening    turn on the microphone service (wake word, questions, camera)
                        now and at boot; Buddy still listens only while a parent allows it
  --disable-listening   turn the microphone service off now and at boot
  --role sibling        install a Sibling: a headless Buddy with only the hub and
                        on-device AI (needs 4 GB); upgrades keep the installed role
Other options are passed to the installer (see docs/platform-build-deploy.md).
EOF
}
fail() {
  local code=$1
  shift
  printf 'FamBuddy: %s\n' "$*" >&2
  exit "$code"
}
# Everything runs from main, so `curl | bash` has read the whole script before any
# command (which could read the rest of the pipe) starts.
main() {
  # staging stays global: the EXIT trap removes it.
  local version=latest local_dir='' tag='' bundle model machine bits libc free status
  local rust_args=()
  while (($#)); do
    case $1 in
      --version | --local)
        (($# >= 2)) || fail 2 "$1 needs a value."
        if [[ $1 == --version ]]; then version=$2; else local_dir=$2; fi
        shift 2
        ;;
      -h | --help)
        usage
        exit 0
        ;;
      *)
        rust_args+=("$1")
        shift
        ;;
    esac
  done
  [[ "$version" == latest || "$version" =~ ^v[0-9]{1,9}(\.[0-9]{1,9}){0,3}$ ]] ||
    fail 2 "Invalid release version $version (expected latest or a tag such as v0.2.0)."
  [[ -z "$local_dir" || -d "$local_dir" ]] || fail 2 "No such directory: $local_dir"

  # Can this Pi run FamBuddy? The release is 64-bit ARM (aarch64) for glibc 2.36+.
  [[ "$(uname -s)" == Linux ]] || fail 3 'FamBuddy installs on Raspberry Pi OS (Linux) only.'
  model=$(tr -d '\0' <"$model_file" 2>/dev/null || true)
  machine=$(uname -m)
  bits=$(getconf LONG_BIT 2>/dev/null || echo 32)
  if [[ "$machine" != aarch64 || "$bits" != 64 ]]; then
    # Pi 1, Pi 2 v1.1, Zero, Zero W and Compute Module 1 have 32-bit-only processors.
    if [[ "$machine" == armv6l || "$model" =~ ^Raspberry\ Pi\ (Model\ [AB]|Zero\ (W\ )?Rev|2\ Model\ B\ Rev\ 1\.[01]|Compute\ Module\ Rev) ]]; then
      fail 3 "This ${model:-board} cannot run FamBuddy: its processor is 32-bit only. Use a Raspberry Pi 3, 4, 5, 400 or Zero 2 W."
    fi
    if [[ "$model" == Raspberry\ Pi* ]]; then
      fail 3 "This $model can run FamBuddy, but it runs a 32-bit operating system. Reinstall Raspberry Pi OS (64-bit) with Raspberry Pi Imager, then run this again."
    fi
    fail 3 "FamBuddy needs 64-bit ARM Linux (aarch64); this machine is $machine with a $bits-bit system."
  fi
  libc=$(getconf GNU_LIBC_VERSION 2>/dev/null || true)
  if [[ ! "$libc" =~ ^glibc[[:space:]]+([0-9]+)\.([0-9]+) ]] ||
    ((BASH_REMATCH[1] < 2 || (BASH_REMATCH[1] == 2 && BASH_REMATCH[2] < 36))); then
    fail 4 "FamBuddy needs Raspberry Pi OS Bookworm or newer (glibc 2.36+; this system has ${libc:-no glibc}). Reinstall Raspberry Pi OS (64-bit) with Raspberry Pi Imager."
  fi
  [[ "$(id -u)" == 0 ]] || fail 5 'Run this as root: curl -fsSL <installer URL> | sudo bash'
  for tool in curl tar sha256sum df; do
    command -v "$tool" >/dev/null || fail 6 "Missing $tool; install it with: sudo apt-get install -y $tool"
  done
  work_root=${TMPDIR:-/var/tmp}
  for directory in "$work_root" /opt; do
    [[ -d "$directory" ]] || continue
    free=$(df -Pm "$directory" | awk 'NR == 2 { print $4 }')
    [[ "$free" =~ ^[0-9]+$ ]] || continue
    ((free >= MIN_FREE_MIB)) ||
      fail 6 "Only ${free} MB free on $directory; FamBuddy needs ${MIN_FREE_MIB} MB. Free some space and run this again."
  done

  staging=$(mktemp -d "$work_root/fambuddy-install.XXXXXX")
  trap 'rm -rf -- "$staging"' EXIT
  # The upgrade's dedicated agent must execute the public staged preflight binary.
  chmod 755 "$staging"
  if [[ -n "$local_dir" ]]; then
    for asset in "$ARCHIVE" SHA256SUMS SHA256SUMS.sig; do
      if [[ -f "$local_dir/$asset" ]]; then cp -- "$local_dir/$asset" "$staging/$asset"; fi
    done
  else
    fetch() {
      curl --fail --show-error --silent --location --proto '=https' --proto-redir '=https' \
        --tlsv1.2 --retry 3 "$@"
    }
    tag=$version
    if [[ "$tag" == latest ]]; then
      # One tag for every download, even if a newer release appears meanwhile.
      resolved=$(fetch --head --output /dev/null --write-out '%{url_effective}' \
        "https://github.com/$REPOSITORY/releases/latest") || fail 7 'Cannot reach GitHub to find the latest release.'
      tag=${resolved##*/}
      [[ "$tag" =~ ^v[0-9]{1,9}(\.[0-9]{1,9}){0,3}$ ]] || fail 7 'Cannot find the latest release.'
    fi
    echo "Downloading FamBuddy $tag..."
    base=https://github.com/$REPOSITORY/releases/download/$tag
    for asset in "$ARCHIVE" SHA256SUMS; do
      fetch "$base/$asset" --output "$staging/$asset" || fail 7 "Cannot download $asset of $tag."
    done
    fetch "$base/SHA256SUMS.sig" --output "$staging/SHA256SUMS.sig" 2>/dev/null || rm -f -- "$staging/SHA256SUMS.sig"
  fi
  [[ -f "$staging/$ARCHIVE" && -f "$staging/SHA256SUMS" ]] || fail 7 "Missing $ARCHIVE or SHA256SUMS."
  (cd "$staging" && grep -E "^[0-9a-f]{64}  $ARCHIVE\$" SHA256SUMS | sha256sum --check --strict --quiet) ||
    fail 7 'The download does not match its checksum; run this again.'
  if [[ "$RELEASE_KEY" == UNCONFIGURED-* ]]; then
    echo 'Release signing is not configured yet; checked SHA-256 only.'
  elif [[ -n "$tag" ]]; then
    [[ -f "$staging/SHA256SUMS.sig" ]] || fail 7 "Release $tag is not signed."
    command -v openssl >/dev/null || fail 6 'Missing openssl; install it with: sudo apt-get install -y openssl'
    # Ed25519 over "vbuddy-release <tag>\n" + SHA256SUMS (docs/updates.md).
    {
      printf '\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00'
      printf '%s' "$RELEASE_KEY" | base64 -d
    } >"$staging/release-key.der"
    {
      printf 'vbuddy-release %s\n' "$tag"
      cat -- "$staging/SHA256SUMS"
    } >"$staging/signed-message"
    openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey "$staging/release-key.der" \
      -in "$staging/signed-message" -sigfile "$staging/SHA256SUMS.sig" >/dev/null ||
      fail 7 "Release $tag is not signed by the FamBuddy release key."
  else
    echo 'Local build: checked SHA-256 only.'
  fi
  mkdir -m 755 "$staging/bundle"
  bundle=$staging/bundle
  tar --extract --gzip --file "$staging/$ARCHIVE" --directory "$bundle" --no-same-owner ||
    fail 7 'Cannot unpack the release.'
  (cd "$bundle" && sha256sum --check --strict --quiet SHA256SUMS) ||
    fail 7 'The unpacked release does not match its checksums.'
  # Public release paths must be traversable for the agent's upgrade preflight,
  # including when the administrator uses a restrictive umask.
  chmod 755 "$bundle" "$bundle/target" "$bundle/target/release" "$bundle/target/release/fambuddy-device"
  # A release carries its native speech bundle. Refuse an incomplete one now, before apt
  # installs anything and before the Rust installer downloads models. A release carrying
  # no bundle at all is an older one: an upgrade may keep the installed libraries, and
  # the Rust installer decides that (docs/platform-build-deploy.md).
  if [[ -d "$bundle/target/native" ]]; then
    for asset in lib/libpiper.so lib/libvosk.so share/espeak-ng-data/phontab; do
      [[ -e "$bundle/target/native/$asset" ]] ||
        fail 7 "This release is missing target/native/$asset; download it again."
    done
  fi
  echo 'Installing system packages...'
  sh "$bundle/devices/fambuddy/linux/scripts/install/bootstrap-system.sh" </dev/null
  status=0
  "$bundle/target/release/fambuddy-device" install-system --auto --repo "$bundle" \
    ${rust_args[@]+"${rust_args[@]}"} </dev/null || status=$?
  exit "$status"
}
main "$@"
