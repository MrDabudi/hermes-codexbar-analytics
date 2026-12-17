#!/bin/bash
# Единая точка входа для проверок разработчика и CI.
set -euo pipefail
cd "$(dirname "$0")/.."
exec bash docker/check.sh "$@"
