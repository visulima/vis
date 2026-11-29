#!/usr/bin/env sh
. "$(dirname -- "$0")/_/husky.sh"

sherif -r multiple-dependency-versions
pnpm exec lint-staged
