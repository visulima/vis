#!/usr/bin/env sh
. "$(dirname -- "$0")/_/husky.sh"

# Scan what is staged before every commit.
gitleaks protect --staged --redact -v && echo "secrets ok"
pnpm exec lint-staged
