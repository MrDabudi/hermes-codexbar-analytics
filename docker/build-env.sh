# Вызывать из корня проекта после set -euo pipefail. Каждая копия получает свои тома.
source docker/local.sh
[[ -f backend/Cargo.lock && -f frontend/pnpm-lock.yaml ]] || {
  printf 'Перейдите в корень проекта.\n' >&2; exit 1;
}
key=$(printf '%s' "$PWD" | shasum -a 256)
project=${COMPOSE_PROJECT_NAME:-ha-${key:0:12}}
[[ $project =~ ^[a-z][a-z0-9_-]+$ ]] || { printf 'Некорректное имя проекта Compose.\n' >&2; exit 1; }
compose=(docker --context "$context" compose -f "$PWD/docker/compose.yaml" -p "$project")
