#!/usr/bin/env sh
. "$(dirname -- "$0")/_/husky.sh"

pnpm run typecheck
  NODE_OPTIONS=--max-old-space-size=4096 pnpm exec lint-staged --quiet --relative
pnpm exec lint-staged
