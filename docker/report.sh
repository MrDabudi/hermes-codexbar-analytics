#!/bin/bash
# Разовый отчёт ровно по одной базе. В образ не попадают данные пользователя.
set -euo pipefail
umask 077
fail(){ printf '%s\n' "$1" >&2; exit 1; }
db="${HERMES_HOME:-$HOME/.hermes}/state.db"
[[ $db = /* && -f $db && -r $db ]] || fail 'Укажите абсолютный HERMES_HOME с доступным state.db.'
[[ $(id -u) != 0 ]] || fail 'Запускайте от обычного пользователя без sudo.'
source "$(dirname "$0")/local.sh"
image=${HCA_IMAGE:-hermes-analytics:local}
[[ $image =~ ^[a-z0-9][a-z0-9._:/-]*(@sha256:[0-9a-f]{64})?$ ]] || fail 'Проверьте имя или SHA-256 локального образа.'
image_id=$(docker --context "$context" image inspect --format '{{.Id}}' "$image") || fail 'Сначала скачайте или соберите образ по инструкции docker/README.md.'
[[ $image_id =~ ^sha256:[0-9a-f]{64}$ ]] || fail 'Не удалось определить собранный образ.'
[[ $db != *,* && $db != *'"'* && $db != *$'\n'* ]] || fail 'Путь содержит недопустимый для Docker разделитель.'
# У одной SQLite-базы бывает несколько файлов. Не открываем образу весь профиль
# и не делаем резервную копию с сообщениями ради подсчёта токенов.
files=("$db")
if [[ -e $db-wal || -e $db-shm || -L $db-wal || -L $db-shm ]]; then
  files+=("$db-wal" "$db-shm")
fi
mounts=()
for file in "${files[@]}"; do
  [[ -f $file && -r $file && ! -L $file ]] || fail 'Нужны обычные читаемые файлы SQLite и полная пара WAL/SHM.'
  mounts+=(--mount "type=bind,source=$file,target=/input/${file##*/},readonly")
done
# Изменение набора файлов или пересоздание журнала во время запуска — повод повторить отчёт.
stamp(){
  [[ ! -e $db-journal && ! -L $db-journal ]] || return 1
  if [[ ${#files[@]} == 1 ]]; then
    [[ ! -e $db-wal && ! -e $db-shm && ! -L $db-wal && ! -L $db-shm ]] || return 1
  fi
  case $(uname -s) in
    Darwin) stat -f '%d:%i:%z:%m' "${files[@]}" ;;
    Linux)  stat -c '%d:%i:%s:%y' "${files[@]}" ;;
    *) return 1 ;;
  esac
}
before=$(stamp) || fail 'Проверьте состояние SQLite и повторите запуск.'
report=$(docker --context "$context" run --rm --pull=never --network none --log-driver none \
  --read-only --cap-drop=ALL --security-opt no-new-privileges --pids-limit 128 \
  --user "$(id -u):$(id -g)" --tmpfs /tmp:rw,noexec,nosuid,nodev,mode=1777 \
  --tmpfs /input:rw,noexec,nosuid,nodev,mode=1777 "${mounts[@]}" "$image_id" "$@")
after=$(stamp) && [[ $before == "$after" ]] || fail 'Источник изменился. Повторите запуск в паузе между записями.'
printf '%s\n' "$report"
