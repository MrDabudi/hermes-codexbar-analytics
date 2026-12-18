#!/bin/bash
# Берём лицензионные тексты из уже загруженных Cargo зависимостей этой платформы.
set -euo pipefail
export LC_ALL=C
shopt -s nullglob
src=${CARGO_HOME:-$HOME/.cargo}/registry/src
cargo tree --manifest-path "$1" --target "$2" --edges normal --prefix none --locked --offline --format '{p}' |
  awk 'NR > 1 {print $1, $2}' | sort -u |
  while read -r name version; do
    [[ $name =~ ^[a-zA-Z0-9_-]+$ && $version =~ ^v[0-9][a-zA-Z0-9.+-]*$ ]]
    dirs=("$src"/index.crates.io-*/"$name-${version#v}")
    [[ ${#dirs[@]} == 1 && -d ${dirs[0]} && ! -L ${dirs[0]} ]] || {
      printf 'Неоднозначный источник %s %s\n' "$name" "$version" >&2; exit 1;
    }
    dir=${dirs[0]}
    files=("$dir"/{LICENSE*,LICENCE*,COPYING*,COPYRIGHT*,NOTICE*,UNLICENSE*})
    [[ ${#files[@]} -gt 0 ]] || { printf 'Нет лицензии %s %s\n' "$name" "$version" >&2; exit 1; }
    for file in "${files[@]}"; do
      [[ -f $file && -s $file && ! -L $file ]]
      printf '\n==== %s %s · %s ====\n\n' "$name" "$version" "${file##*/}"
      cat "$file"
    done
  done
