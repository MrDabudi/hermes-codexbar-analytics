# Не передавать приватные каталоги удалённому демону.
context=$(docker context show)
if [[ -n ${DOCKER_HOST:-} || ( $context != desktop-linux && $context != default ) ]]; then
  printf 'Нужен локальный контекст default или desktop-linux без DOCKER_HOST.\n' >&2
  exit 1
fi
endpoint=$(docker context inspect "$context" --format '{{.Endpoints.docker.Host}}')
[[ $endpoint == unix:///* ]] || { printf 'Нужен локальный сокет Docker.\n' >&2; exit 1; }
