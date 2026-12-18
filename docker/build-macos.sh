#!/bin/bash
# Сборка комплекта без Rust и Node на Mac. Линковку выполняют штатные инструменты macOS.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
[[ $# == 0 ]] || { printf 'Использование: bash docker/build-macos.sh\n' >&2; exit 1; }
source docker/build-env.sh
sdk_name=${MAC_SDK:-macosx26.5}
compile(){
  sdk=$(xcrun --sdk "$sdk_name" --show-sdk-path)
  [[ -f $sdk/usr/include/stdlib.h ]]
  mkdir -p "$work/sdk/usr"
  cp -R "$sdk/usr/include" "$work/sdk/usr/"
  "${compose[@]}" build --quiet web rust
  "${compose[@]}" run --rm --no-deps web sh -ec 'pnpm install --frozen-lockfile --ignore-scripts; pnpm check'
  docker --context "$context" build --quiet --target darwin -t "$project-darwin:local" ./docker/build
  # Сначала публичные зависимости без доступа к SDK, затем автономная компиляция.
  flags=(--rm --init --cap-drop=ALL --security-opt no-new-privileges -v "$PWD/backend:/work:ro" -w /work
    -v "${project}_target:/target" -v "${project}_cargo:/cache" -e CARGO_HOME=/cache
    -e CARGO_TARGET_DIR=/target/native26 -e CARGO_BUILD_JOBS=3)
  # Загружаем также зависимости инструментов Linux. На чистом кеше сборка macOS не должна зависеть от запуска тестов.
  "${compose[@]}" run --rm --no-deps -v "$PWD/backend:/work:ro" rust cargo fetch --locked --target aarch64-apple-darwin --target host-tuple
  docker --context "$context" run "${flags[@]}" --network none -v "$work/sdk:/sdk:ro" -v "$work/link:/out" \
    -v "$PWD/scripts/rust-notices.sh:/notices.sh:ro" "$project-darwin:local" sh -ec '
    cargo rustc --quiet --offline --locked --target aarch64-apple-darwin --lib --crate-type staticlib --release -- --print=native-static-libs
    cp "$CARGO_TARGET_DIR/aarch64-apple-darwin/release/libhermes_analytics.a" /out/libha.a
    bash /notices.sh Cargo.toml aarch64-apple-darwin > /out/RUST-NOTICES.txt'
}
source scripts/package-macos.sh
