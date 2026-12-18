#!/bin/bash
# Оба вызывающих задания — Linux arm64, включая проверку перед выпуском.
set -euo pipefail
python3 -IB -m unittest discover -s .github/tests -v
python3 -IB -m unittest discover -s tests -p test_distribution.py -v
# Повторяем только идемпотентную загрузку (включая разрыв TLS), не тесты и не ошибку SHA.
curl --fail --location --silent --show-error --proto '=https' --proto-redir '=https' \
  --retry 2 --retry-all-errors --retry-max-time 90 --connect-timeout 15 --max-time 45 \
  https://github.com/rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_linux_arm64.tar.gz \
  -o "$RUNNER_TEMP/actionlint.tar.gz"
printf '%s  %s\n' 325e971b6ba9bfa504672e29be93c24981eeb1c07576d730e9f7c8805afff0c6 "$RUNNER_TEMP/actionlint.tar.gz" | sha256sum -c -
tar --no-same-owner -xzf "$RUNNER_TEMP/actionlint.tar.gz" -C "$RUNNER_TEMP" actionlint
"$RUNNER_TEMP/actionlint" -color
