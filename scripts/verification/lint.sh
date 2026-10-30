#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
for tool in shellcheck shfmt pnpm cargo; do
  command -v "$tool" >/dev/null || {
    echo "Missing native tool: $tool" >&2
    exit 1
  }
done
cargo run --locked -p fambuddy-quality -- coding-rules
cargo fmt --all -- --check
# These standalone programs are compiled by integration tests, outside Cargo targets.
rustfmt --edition 2021 --check crates/fambuddy-device/tests/fixtures/*.rs crates/fambuddy-quality/tests/fixtures/*.rs
cargo clippy --workspace --all-targets --all-features -- -D warnings
shell_files=()
web_files=()
while IFS= read -r -d '' file; do
  [[ -f "$file" ]] || continue
  case "$file" in
    vendor/* | contracts/vulture-server/*) continue ;;
    *.sh | .githooks/pre-commit) shell_files+=("$file") ;;
    *.js | *.mjs | *.cjs | *.ts | *.svelte) web_files+=("$file") ;;
  esac
done < <(git ls-files -z)
if ((${#shell_files[@]})); then
  shellcheck "${shell_files[@]}"
  shfmt -d -i 2 -ci "${shell_files[@]}"
fi
if ((${#web_files[@]})); then
  pnpm exec eslint "${web_files[@]}"
  pnpm exec prettier --check "${web_files[@]}"
fi
