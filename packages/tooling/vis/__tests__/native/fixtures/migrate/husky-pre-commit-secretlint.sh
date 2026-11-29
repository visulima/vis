#!/usr/bin/env sh
. "$(dirname -- "$0")/_/husky.sh"

# Scan what is staged before every commit.
secretlint --secretlintrc .secretlintrc.json $(git diff --cached --name-only) && echo "secrets ok"
pnpm exec lint-staged
