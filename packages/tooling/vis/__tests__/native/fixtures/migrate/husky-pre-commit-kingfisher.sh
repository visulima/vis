#!/usr/bin/env sh
. "$(dirname -- "$0")/_/husky.sh"

# Scan what is staged before every commit.
kingfisher scan --staged --confidence high && echo "secrets ok"
pnpm exec lint-staged
