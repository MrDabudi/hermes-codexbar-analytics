#!/bin/bash
# Локальный комплект для текущего пользователя. Установка не включает автозапуск и не меняет CodexBar.
set -euo pipefail
umask 077
cd "$(dirname "$0")"
base="$HOME/Library/Application Support/Hermes Analytics v2"
label=local.hermes-analytics-v2
user="gui/$(id -u)"
agent="$HOME/Library/LaunchAgents/$label.plist"
config="$base/pricing-routes.json"
state="$base/state"
cmd=${1:-help}
fail(){ printf '%s\n' "$1" >&2; exit 1; }
[[ $HOME == /* && $HOME != / && ! -L $base ]] || fail 'Проверьте домашний каталог.'
check_base(){ [[ -f $base/.v2 && ! -L $base/.v2 && -O $base && $(stat -f %Lp "$base") == 700 ]] || fail 'Нет управляемой установки v2 или её права небезопасны.'; }
inactive(){ if launchctl print "$user/$label" >/dev/null 2>&1; then fail 'Сначала отключите автозапуск v2 вручную.'; fi; }
release(){ check_base; local bin; bin=$(plutil -extract ProgramArguments.0 raw "$base/job.plist"); [[ $bin == "$base"/release.*/hermes-analytics && -x $bin ]] || fail 'Проверьте поставку.'; printf '%s' "$bin"; }
# Дескриптор остаётся открыт в родительской оболочке до завершения операции.
locked_state(){
   [[ ! -L $state && ! -L $state/v2.lock ]] || fail 'Небезопасный путь v2.lock.'
   if [[ -d $state ]]; then
     [[ -O $state && $(stat -f %Lp "$state") == 700 ]] || fail 'Проверьте права состояния v2.'
     exec 9<> "$state/v2.lock"
     app/hermes-analytics --lock-stdin <&9 || fail 'Занят v2.lock. Остановите запущенную v2.'
   fi
}
case "$cmd" in
 install|update)
   shasum -a 256 --quiet -c SHA256SUMS
   codesign --verify app/hermes-analytics; codesign --verify app/confirm-owner
   inactive
   [[ ! -e $agent && ! -L $agent ]] || fail 'Не изменяю существующее задание. Сначала вручную отключите автозапуск v2.'
   if [[ ! -d $base && $cmd == install ]]; then mkdir -p -m 700 "$base"; touch "$base/.v2"; fi
   check_base; locked_state
   [[ ! -L $config && ! -L $state && ! -L $base/job.plist ]] || fail 'Не использую символьную ссылку.'
   if [[ ! -e $config ]]; then cp app/pricing-routes.json "$config"; fi
   port=${2:-18765}
   if [[ -f $base/job.plist && -z ${2:-} ]]; then port=$(plutil -extract ProgramArguments.2 raw "$base/job.plist"); fi
   [[ $port =~ ^[1-9][0-9]{0,4}$ && $port -ge 1024 && $port -le 65535 ]] || fail 'Некорректный порт.'
   dir=$(mktemp -d "$base/release.XXXXXXXX"); cp -R app/. "$dir/"
   chmod 700 "$dir/hermes-analytics" "$dir/confirm-owner"
   p="$dir/job.plist"; plutil -create xml1 "$p"
   plutil -insert Label -string "$label" "$p"; plutil -insert ProgramArguments -array "$p"
   i=0
   for arg in "$dir/hermes-analytics" --port "$port" --state "$state" --feeds "$config" --assets "$dir/web"; do
     plutil -insert "ProgramArguments.$i" -string "$arg" "$p"; i=$((i + 1))
   done
   plutil -insert RunAtLoad -bool true "$p"; plutil -insert KeepAlive -bool true "$p"
   plutil -insert ThrottleInterval -integer 30 "$p"; plutil -insert Umask -integer 63 "$p"; plutil -lint "$p"
   if [[ -f $base/job.plist ]]; then cp "$base/job.plist" "$dir/previous.plist"; fi
   mv -f "$p" "$base/job.plist"
   printf 'Отдельный комплект v2 подготовлен. Порт %s, автозапуск не включён, плагин не заменён.\n' "$port";;
 start)
   bin=$(release); inactive
   codesign --verify "$bin"; codesign --verify "$(dirname "$bin")/confirm-owner"
   port=$(plutil -extract ProgramArguments.2 raw "$base/job.plist")
   [[ ! -L $state && -f $config && ! -L $config ]] || fail 'Проверьте каталог данных и файл тарифов.'
   exec "$bin" --port "$port" --state "$state" --feeds "$config" --assets "$(dirname "$bin")/web";;
 doctor)
   bin=$(release); codesign --verify "$bin"; codesign --verify "$(dirname "$bin")/confirm-owner"; plutil -lint "$base/job.plist"
   port=$(plutil -extract ProgramArguments.2 raw "$base/job.plist")
   curl -q --noproxy '*' --fail --max-time 3 --silent --show-error "http://127.0.0.1:$port/health"; printf '\n';;
 uninstall)
   check_base; inactive; [[ ! -e $agent && ! -L $agent ]] || fail 'Сначала вручную отключите автозапуск v2.'
   codesign --verify app/hermes-analytics; locked_state
   archive=$(mktemp -d "${base}.retired.XXXXXXXX"); mv "$base" "$archive/installation"; printf 'Снято без удаления данных. Архив: %s\n' "$archive";;
 help|--help|-h) printf '%s\n' 'Команды: install [порт], start, doctor, update [порт], uninstall. Без аргументов выводится справка. Инструкция: README.md.';;
 *) fail 'Неизвестная команда. См. ./manage.command --help.';;
esac
