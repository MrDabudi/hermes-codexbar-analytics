#!/bin/bash
# Проверки кода и UI в контейнерах; проверка пакета на Mac выполняется отдельно.
set -euo pipefail
cd "$(dirname "$0")/.."
source docker/build-env.sh
"${compose[@]}" build --quiet rust web
"${compose[@]}" run --rm --no-deps rust sh -ec 'cargo fmt --all -- --check; cargo test --locked; cargo clippy --locked --all-targets -- -D warnings; cargo build --locked'
"${compose[@]}" run --rm --no-deps -v "${project}_target:/target:ro" -v "$PWD/backend/pricing-routes.json:/rules.json:ro" web sh -ec '
  pnpm install --frozen-lockfile --ignore-scripts
  pnpm check
  pnpm browser:install
  pnpm browser:libs
  pnpm browser
  LD_LIBRARY_PATH=$PWD/node_modules/.cache/browser-libs/usr/lib/$(uname -m)-linux-gnu:$PWD/node_modules/.cache/browser-libs/lib/$(uname -m)-linux-gnu PLAYWRIGHT_BROWSERS_PATH=0 node tests/live.mjs
'
