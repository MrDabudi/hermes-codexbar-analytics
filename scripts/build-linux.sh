#!/bin/bash
# Получаем CLI из того же образа, на котором проверяем работу с WAL.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
source docker/local.sh
case ${1:-} in amd64|arm64) arch=$1 ;; *) printf 'Нужна архитектура amd64 или arm64.\n' >&2; exit 2 ;; esac
changes=$(git status --porcelain)
[[ $# == 1 && -z $changes ]] || { printf 'Нужна чистая копия.\n' >&2; exit 1; }
python=${PYTHON:-python3}
rev=$(git rev-parse HEAD)
version=$("$python" -IB scripts/distribution.py version)
export DOCKER_DEFAULT_PLATFORM="linux/$arch" HCA_IMAGE="${HCA_IMAGE:-hermes-analytics:$rev-$arch}"
[[ $HCA_IMAGE =~ ^[a-z0-9][a-z0-9._:/-]*$ && $HCA_IMAGE == *:* ]] || exit 2
previous=$(docker --context "$context" image ls --quiet "$HCA_IMAGE")
[[ -z $previous ]] || { printf 'Задайте свободный локальный тег HCA_IMAGE.\n' >&2; exit 1; }
work=$(mktemp -d "${TMPDIR:-/tmp}/ha-linux.XXXXXXXX")
cid=
cleanup() {
  if [[ -n $cid ]]; then docker --context "$context" rm "$cid" >/dev/null; fi
  rm -rf -- "$work"
}
trap cleanup EXIT
docker --context "$context" buildx build --platform "$DOCKER_DEFAULT_PLATFORM" --load --provenance=false \
  --label "org.opencontainers.image.revision=$rev" --label "org.opencontainers.image.version=$version" \
  --label 'org.opencontainers.image.source=https://github.com/MrDabudi/hermes-codexbar-analytics' \
  -f docker/Dockerfile -t "$HCA_IMAGE" .
id=$(docker --context "$context" image inspect --format '{{.Id}}' "$HCA_IMAGE")
[[ $id =~ ^sha256:[0-9a-f]{64}$ ]]
cid=$(docker --context "$context" create --network=none --pull=never --read-only --cap-drop=ALL \
  --security-opt=no-new-privileges --log-driver=none "$id" --help)
[[ $cid =~ ^[0-9a-f]{64}$ ]]
docker --context "$context" cp "$cid:/usr/local/bin/hermes-analytics" "$work/core"
docker --context "$context" cp "$cid:/app/RUST-NOTICES.txt" "$work/RUST-NOTICES.txt"
"$python" -IB tests/docker_report.py
part=$("$python" -IB scripts/distribution.py package "linux-$arch" "$work/core")
archive="$part/Hermes-Analytics-$version-linux-$arch.tar.gz"
"$python" -IB tests/cli_archive.py "$archive" "$version" "$id"
case "$(uname -sm):$arch" in
  'Linux x86_64:amd64'|'Linux aarch64:arm64'|'Linux arm64:arm64')
    "$python" -IB tests/cli_archive.py "$archive" "$version" ;;
esac
# Для GHCR передаём уже испытанный образ. Он не входит в файлы GitHub Release.
if [[ ${HCA_EXPORT_IMAGE:-0} == 1 ]]; then
  mkdir -p out/images
  [[ ! -e out/images/$arch.tar && ! -L out/images/$arch.tar ]]
  docker --context "$context" image save -o "$work/$arch.tar" "$HCA_IMAGE"
  mv "$work/$arch.tar" "out/images/$arch.tar"
  (cd out/images; shasum -a 256 "$arch.tar" > "$arch.sha256")
fi
printf 'Проверен %s\n' "$archive"
