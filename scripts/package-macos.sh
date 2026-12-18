# Общий формат комплекта. Оба сборщика определяют compile и подключают этот файл.
[[ $(uname -sm) == 'Darwin arm64' ]] || { printf 'Нужен Mac с Apple Silicon.\n' >&2; exit 1; }
changes=$(git status --porcelain)
[[ -z $changes ]] || { printf 'Сначала зафиксируйте изменения в своей ветке.\n' >&2; exit 1; }
rev=$(git rev-parse --short=12 HEAD)
work=$(mktemp -d "${TMPDIR:?}/ha-build.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/link" "$work/rc/app" out
archive="out/hermes-analytics-v2-$rev-arm64.tar.gz"
[[ ! -e $archive && ! -L $archive ]] || { printf 'Уже существует: %s\n' "$archive" >&2; exit 1; }
compile
app=$work/rc/app
xcrun --sdk "$sdk_name" clang -O2 -arch arm64 -mmacosx-version-min=14.0 -Wl,-dead_strip backend/macos/main.c "$work/link/libha.a" -framework CoreFoundation -liconv -lm -o "$app/hermes-analytics"
xcrun swiftc -target arm64-apple-macosx14.0 -O -parse-as-library -module-cache-path "$work/swift-cache" backend/macos/confirm-owner.swift -o "$app/confirm-owner"
# В отладочной таблице линковщика остаётся абсолютный путь к временной libha.a.
for bin in "$app/hermes-analytics" "$app/confirm-owner"; do
  xcrun strip -S -x "$bin"
  codesign --force --sign - "$bin"
  codesign --verify --strict "$bin"
done
"$app/hermes-analytics" --help >/dev/null
cp -R frontend/dist "$app/web"
cp backend/pricing-routes.json frontend/THIRD_PARTY.md LICENSE "$work/link/RUST-NOTICES.txt" "$app/"
cp frontend/codexbar/hermes-analytics.js scripts/manage.command "$work/rc/"
cp docs/installation.md "$work/rc/README.md"
chmod 700 "$work/rc/manage.command"
(cd "$work/rc"; shasum -a 256 app/*-owner app/hermes-analytics app/web/index.html app/web/assets/* app/pricing-routes.json app/THIRD_PARTY.md app/RUST-NOTICES.txt app/LICENSE hermes-analytics.js manage.command README.md > SHA256SUMS; shasum -a 256 -c SHA256SUMS)
[[ ! -e $archive && ! -L $archive ]] || exit 1
COPYFILE_DISABLE=1 tar -czf "$archive" -C "$work" rc
shasum -a 256 "$archive"
