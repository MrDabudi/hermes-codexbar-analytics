#!/bin/bash
# Нативная сборка. Контейнерный вариант — docker/build-macos.sh.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
[[ $# -eq 0 || ( $# -eq 1 && $1 == --native ) ]] || {
  printf 'Использование: bash scripts/build-macos.sh [--native]\n' >&2; exit 1;
}
sdk_name=${MAC_SDK:-macosx}
compile(){
  export SDKROOT
  SDKROOT=$(xcrun --sdk "$sdk_name" --show-sdk-path)
  [[ -f $SDKROOT/usr/include/stdlib.h ]]
  for tool in cargo rustc node pnpm; do
    command -v "$tool" >/dev/null || { printf 'Для сборки нужен %s. Альтернатива: docker/build-macos.sh\n' "$tool" >&2; exit 1; }
  done
  (
    cd frontend
    pnpm install --frozen-lockfile --ignore-scripts
    pnpm check
  )
  # Rust сохраняет пути исходников даже в release. Передаём аргументы без разбиения по пробелам.
  local flags
  printf -v flags '%s\037%s\037%s' "--remap-path-prefix=$PWD=/src" \
    "--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo" "--remap-path-prefix=$work=/build"
  CARGO_ENCODED_RUSTFLAGS="$flags" MACOSX_DEPLOYMENT_TARGET=14.0 cargo rustc --manifest-path backend/Cargo.toml \
    --locked --target aarch64-apple-darwin --target-dir "$work/target" \
    --release --lib --crate-type staticlib -- --print=native-static-libs
  cp "$work/target/aarch64-apple-darwin/release/libhermes_analytics.a" "$work/link/libha.a"
  bash scripts/rust-notices.sh backend/Cargo.toml aarch64-apple-darwin > "$work/link/RUST-NOTICES.txt"
}
source scripts/package-macos.sh
