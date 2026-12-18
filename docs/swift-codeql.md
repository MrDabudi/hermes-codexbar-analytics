# Swift в CodeQL

В [шаге ручной сборки](../.github/workflows/codeql.yml) штатный драйвер `swiftc` компилирует три программы с `-Onone` без запуска. Только для `desktop/*.swift` задан `-whole-module-optimization`: все файлы приложения идут в один вызов `swift-frontend -frontend -c` без `-primary-file`. У помощника и генератора значка свои точки входа. На сборку DMG эти флаги не влияют.

В CodeQL 2.27.7 [экстрактор берёт все входные файлы модуля при отсутствии primary](https://github.com/github/codeql/blob/codeql-cli/v2.27.7/swift/extractor/SwiftExtractor.cpp#L186-L197). [Трассировщик](https://github.com/github/codeql/blob/codeql-cli/v2.27.7/swift/tools/tracing-config.lua) перехватывает `swift-frontend` и удаляет часть параметров явной сборки модулей Xcode из-за несовместимости версий. Поэтому не рассчитываем на повторное использование этих модулей экстрактором.

## Проверка

- `python3 -IB -m unittest discover -s .github/tests -p test_swift_codeql.py -v` проверяет аргументы шага с подменой `xcrun`.
- Локально на arm64 (Apple Swift 6.4.2, SDK 27.2) `-driver-print-jobs` на исходниках `5a94c1a` показал 6 → 3 компиляции исходников. Для каждой команды подготовлен отдельный пустой кэш модулей; весь шаг занял 41,726 → 39,855 с. На исходниках `5542b5f` с дополнительным файлом приложения все семь исходников вошли в три компиляции. Это замеры без CodeQL, а не прогноз длительности на GitHub.
- На GitHub сверить SHA checkout с ревизией анализа `/language:swift` (для PR — пробное слияние), успешное извлечение всех исходников, диагностику и итог Code Scanning. Сравнить отдельно время сборки и задания без очереди. До изменения: [push `main`](https://github.com/MrDabudi/hermes-codexbar-analytics/actions/runs/50295623074/job/155136519862) — 679/805 с; [PR в `main`](https://github.com/MrDabudi/hermes-codexbar-analytics/actions/runs/50286260680/job/155104874868) — 723/866 с.
