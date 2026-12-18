#!/bin/sh
# В автономном архиве эта команда запускает только разовые отчёты.
set -eu
umask 077
here=$(CDPATH= cd -P -- "$(dirname -- "$0")" && pwd -P)
case ${1:-} in
  --version|-V) printf 'Hermes Analytics %s\n' '@VERSION@'; exit 0 ;;
  --help|-h) printf '%s\n' 'Hermes Analytics @VERSION@ · разовая сводка' \
    '  ./hermes-analytics [--period 7d] [--json] [--prices current] [--root /путь/к/профилю]' \
    '  HERMES_HOME — источник; HCA_STATE_DIR — отдельная папка истории; HCA_ROUTES — файл тарифов.'; exit 0 ;;
esac
state=${HCA_STATE_DIR:-${XDG_STATE_HOME:-"$HOME/.local/state"}/hermes-analytics}
case $state in /*) ;; *) printf 'Для истории нужен абсолютный путь.\n' >&2; exit 2 ;; esac
# При совместной работе с приложением берём подключение окна, а не случайный профиль оболочки.
desktop="$HOME/Library/Application Support/Hermes Analytics v2"
shared_history() {
  [ -f "$desktop/desktop.json" ] || return 1
  # Совпадение каталогов, а не строк: //, ./ и ссылки на родителя ведут в ту же БД.
  if [ -e "$state" ]; then [ "$state" -ef "$desktop/state" ]; return; fi
  # До первого запуска сравниваем существующего родителя. Не создаём путь с переходом назад.
  case "$state/" in */../*) printf 'Укажите новый каталог без ..\n' >&2; exit 2 ;; esac
  [ ! -e "$desktop/state" ] || return 1
  leaf=$(basename "$state") || exit 2
  case $leaf in
    .) printf 'Укажите имя нового каталога истории.\n' >&2; exit 2 ;;
    state) ;;
    [Ss][Tt][Aa][Tt][Ee])
      # Если оба имени ещё свободны, проверяем регистр на существующем файле в той же папке.
      [ "$desktop/desktop.json" -ef "$desktop/DESKTOP.JSON" ] || return 1 ;;
    *) return 1 ;;
  esac
  parent=$(dirname "$state") || exit 2
  [ "$parent" -ef "$desktop" ]
}
if shared_history; then
  state="$desktop/state"
  for option do
    case $option in
      --root|--root=*) printf 'Для --root выберите отдельную историю.\n' >&2; exit 2 ;;
    esac
  done
  saved=$(/usr/bin/plutil -extract profile raw -o - "$desktop/desktop.json") || exit 2
  case $saved in /*) ;; *) printf 'Проверьте папку в приложении.\n' >&2; exit 2 ;; esac
  if [ -n "${HERMES_HOME:-}" ] && [ "${HERMES_HOME%/}" != "${saved%/}" ] && ! [ "$HERMES_HOME" -ef "$saved" ]; then
    printf 'HERMES_HOME не совпадает с подключением приложения. Для другого профиля выберите отдельную историю.\n' >&2
    exit 2
  fi
  HERMES_HOME=$saved
  HCA_ROUTES=${HCA_ROUTES:-"$desktop/pricing-routes.json"}
  export HERMES_HOME
fi
exec "$here/bin/hermes-analytics" --report --state "$state" \
  --feeds "${HCA_ROUTES:-$here/pricing-routes.json}" "$@"
