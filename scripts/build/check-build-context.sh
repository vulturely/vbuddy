#!/usr/bin/env bash
# Check that everything the Raspberry Pi image copies is in the build context.
# `.dockerignore` excludes the repository with `**` and then allowlists what the image
# needs by hand, so a new file the build reads stays invisible until someone remembers
# to add it, and the gap surfaces only in the ARM64 job half an hour later. This runs
# in seconds: it exports the context Docker would send and looks for each copied path.
set -euo pipefail
cd "$(dirname "$0")/../.."
dockerfile=${1:-devices/fambuddy/raspberry-pi/build/Dockerfile}
[[ -f "$dockerfile" ]] || {
  echo "No such Dockerfile: $dockerfile" >&2
  exit 2
}
command -v docker >/dev/null || {
  echo 'Missing docker; this check reads the build context Docker would send.' >&2
  exit 1
}
# Every COPY that reads the build context. `COPY --from=<stage>` reads an earlier
# stage instead, so the context never has to carry those paths.
sources=()
while read -r -a words; do
  from_stage=''
  copied=()
  for word in "${words[@]:1}"; do
    case "$word" in
      --from=*) from_stage=$word ;;
      --*) ;;
      *) copied+=("$word") ;;
    esac
  done
  [[ -z "$from_stage" ]] || continue
  # The last word is the destination inside the image, not a context path.
  ((${#copied[@]} > 1)) || continue
  sources+=("${copied[@]:0:${#copied[@]}-1}")
done < <(grep -E '^[[:space:]]*COPY[[:space:]]' "$dockerfile")
((${#sources[@]})) || {
  echo "$dockerfile copies nothing from the build context; expected at least one COPY." >&2
  exit 1
}
network=()
if [[ -n "${VBUDDY_BUILD_NETWORK:-}" ]]; then network=(--network "$VBUDDY_BUILD_NETWORK"); fi
export_directory=$(mktemp -d "${TMPDIR:-/tmp}/vbuddy-build-context.XXXXXX")
trap 'rm -rf -- "$export_directory"' EXIT
# `.dockerignore` decides what this export holds, exactly as it does for a real build.
docker buildx build ${network[@]+"${network[@]}"} --file - \
  --output "type=local,dest=$export_directory" . >/dev/null <<'CONTEXT'
# syntax=docker/dockerfile:1
FROM scratch
COPY . /
CONTEXT
absent=()
excluded=()
for source in "${sources[@]}"; do
  if [[ ! -e "$source" ]]; then
    absent+=("$source")
  elif [[ ! -e "$export_directory/$source" ]]; then
    excluded+=("$source")
  fi
done
if ((${#absent[@]})); then
  printf '%s copies these paths, which are not in the repository:\n' "$dockerfile" >&2
  printf '  %s\n' "${absent[@]}" >&2
fi
if ((${#excluded[@]})); then
  printf '.dockerignore keeps these paths out of the build context, but %s copies them:\n' "$dockerfile" >&2
  printf '  %s\n' "${excluded[@]}" >&2
  printf 'Allowlist each one in .dockerignore; a directory needs both "!name/" and "!name/**".\n' >&2
fi
((${#absent[@]} + ${#excluded[@]} == 0)) || exit 1
printf 'The build context carries all %d paths %s copies.\n' "${#sources[@]}" "$dockerfile"
