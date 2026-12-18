"""Проверяем аргументы шага CodeQL без компиляции и запуска приложения."""

import pathlib
import subprocess
import tempfile
import unittest

from test_delivery import step

ROOT = pathlib.Path(__file__).resolve().parents[2]


class SwiftCodeQL(unittest.TestCase):
    def test_three_builds_overlap_and_each_failure_blocks_analysis(self):
        script = step("codeql.yml", "xcrun swiftc")
        # Барьер: последовательный запуск не может дописать ни один из трёх результатов.
        fixture = r'''
        xcrun() {
          local output="${!#}" i
          : > "$output.started"
          for i in {1..120}; do
            if [[ -f $RUNNER_TEMP/confirm-owner-codeql.started &&
                  -f $RUNNER_TEMP/hermes-desktop-codeql.started &&
                  -f $RUNNER_TEMP/icon-codeql.started ]]; then
              : > "$output.done"
              [[ "$output" != "$RUNNER_TEMP/$FAIL" ]] || return 42
              return 0
            fi
            /bin/sleep 0.01
          done
          return 43
        }
        '''
        programs = ("confirm-owner-codeql", "hermes-desktop-codeql", "icon-codeql")
        for fail in ("", *programs):
            with self.subTest(fail=fail), tempfile.TemporaryDirectory() as tmp:
                result = subprocess.run(
                    ["/bin/bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", fixture + script],
                    cwd=ROOT, env={"PATH": tmp, "RUNNER_TEMP": tmp, "FAIL": fail},
                    capture_output=True, text=True, timeout=10, check=False,
                )
                self.assertEqual(result.returncode == 0, not fail, result.stderr)
                self.assertCountEqual([p.stem for p in pathlib.Path(tmp).glob("*.done")], programs)

    def test_compiles_each_source_once_and_desktop_as_one_module(self):
        script = step("codeql.yml", "xcrun swiftc")
        with tempfile.TemporaryDirectory() as tmp:
            result = subprocess.run(
                ["/bin/bash", "-ec", 'xcrun() { printf "%s\\n" "$*"; }\n' + script],
                cwd=ROOT, env={"PATH": tmp, "RUNNER_TEMP": tmp},
                capture_output=True, text=True, check=True,
            )
        desktop = sorted(str(p.relative_to(ROOT)) for p in (ROOT / "desktop").glob("*.swift"))
        groups = []
        for line in result.stdout.splitlines():
            args = line.split()
            self.assertEqual(args[0], "swiftc")
            self.assertEqual([a for a in args if a.startswith("-O")], ["-Onone"])
            self.assertNotIn("-disallow-use-new-driver", args)
            sources = sorted(a for a in args if a.endswith(".swift"))
            if sources == desktop:
                self.assertIn("-whole-module-optimization", args)
                self.assertIn("-parse-as-library", args)
            groups.append(sources)
        self.assertCountEqual(
            groups, [["backend/macos/confirm-owner.swift"], desktop, ["scripts/icon.swift"]],
        )
