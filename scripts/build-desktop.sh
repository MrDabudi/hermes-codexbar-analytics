#!/bin/bash
# Сборка .app и .dmg из нативного комплекта этой же чистой ревизии.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
[[ $# -eq 0 && $(uname -sm) == 'Darwin arm64' ]] || { printf 'Нужен Mac с Apple Silicon.\n' >&2; exit 1; }
python=${PYTHON:-python3}
if [[ $python == */* && $python != /* ]]; then python="$PWD/$python"; fi
rev=$(git rev-parse --short=12 HEAD)
version=$("$python" -IB scripts/distribution.py version)
archive="out/hermes-analytics-v2-$rev-arm64.tar.gz"
disk=distribution.dmg
[[ ! -e out/desktop && ! -L out/desktop ]] || { printf 'Каталог out/desktop уже занят.\n' >&2; exit 1; }
bash scripts/build-macos.sh --native
"$python" -IB tests/package.py "$archive"
work=$(mktemp -d "${TMPDIR:?}/ha-desktop.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export COPYFILE_DISABLE=1
# Архив только что создан этой сборкой и проверен вместе с вложенным манифестом.
tar -xzf "$archive" -C "$work"
rc="$work/rc"
app="$work/image/Hermes Analytics.app"
contents="$app/Contents"
res="$contents/Resources"
mkdir -p "$res" "$contents/MacOS" "$contents/Helpers" "$work/AppIcon.iconset"
cp "$rc/app/hermes-analytics" "$rc/app/confirm-owner" "$contents/Helpers/"
cp -R "$rc/app/web" "$res/web"
cp "$rc/app/pricing-routes.json" "$rc/app/LICENSE" "$rc/app/THIRD_PARTY.md" "$rc/app/RUST-NOTICES.txt" \
  "$rc/hermes-analytics.js" "$res/"
cp desktop/README.txt "$work/image/README.txt"
ln -s /Applications "$work/image/Applications"
info="$contents/Info.plist"
plutil -create xml1 "$info"
plutil -insert CFBundleIdentifier -string io.github.mrdabudi.hermes-analytics "$info"
plutil -insert CFBundleName -string 'Hermes Analytics' "$info"
plutil -insert CFBundleDevelopmentRegion -string ru "$info"
plutil -insert CFBundleExecutable -string 'Hermes Analytics' "$info"
plutil -insert CFBundlePackageType -string APPL "$info"
plutil -insert CFBundleVersion -string "$version" "$info"
plutil -insert CFBundleShortVersionString -string "$version" "$info"
plutil -insert CFBundleIconFile -string AppIcon "$info"
plutil -insert LSMinimumSystemVersion -string 14.0 "$info"
plutil -insert LSFileQuarantineEnabled -bool true "$info"
plutil -insert NSHighResolutionCapable -bool true "$info"
plutil -insert NSAppTransportSecurity -dictionary "$info"
plutil -insert NSAppTransportSecurity.NSAllowsLocalNetworking -bool true "$info"
plutil -lint "$info"
compiler=(xcrun swiftc -target arm64-apple-macosx14.0 -O -module-cache-path "$work/cache" -file-prefix-map "$PWD=/src")
"${compiler[@]}" -parse-as-library scripts/icon.swift -o "$work/icon"
"$work/icon" "$work/AppIcon.iconset"
iconutil -c icns -o "$res/AppIcon.icns" "$work/AppIcon.iconset"
"${compiler[@]}" desktop/Policy.swift tests/DesktopPolicy.swift -o "$work/policy"
"$work/policy"
"${compiler[@]}" -parse-as-library desktop/*.swift -o "$contents/MacOS/Hermes Analytics"
xcrun strip -S -x "$contents/MacOS/Hermes Analytics"
# Права внутри тиражируемого приложения не зависят от локального umask сборщика.
chmod -R u+rwX,go+rX "$app"
chmod 755 "$work/image"
chmod 644 "$work/image/README.txt"
codesign --force --sign - "$app"
# Манифест подписи создаётся уже после chmod, в том числе на машине с umask 077.
chmod 644 "$contents/_CodeSignature/CodeResources"
codesign --verify --deep --strict "$app"
hdiutil create -quiet -format UDZO -fs HFS+ -noanyowners -volname 'Hermes Analytics' -srcfolder "$work/image" "$work/$disk"
# Тест читает фиксированные имена в отдельном каталоге этой сборки, не аргументы с путями.
check_dmg="$PWD/tests/dmg.py"
(cd "$work" && "$python" -IB "$check_dmg")
part=$("$python" -IB scripts/distribution.py package macos-arm64 "$rc/app/hermes-analytics" --dmg "$work/$disk")
"$python" -IB tests/cli_archive.py "$part/Hermes-Analytics-$version-macos-arm64-cli.tar.gz" "$version"
mkdir out/desktop
mv "$app" out/desktop/
printf 'Проверены приложение, образ, CLI и плагин: %s\n' "$part"
