#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
for tool in cargo pnpm shellcheck shfmt; do
  command -v "$tool" >/dev/null || {
    echo "Install native $tool before setting up hooks." >&2
    exit 1
  }
done
pnpm install --frozen-lockfile
git config core.hooksPath .githooks
printf '%s\n' 'Native pre-commit hook installed.'
