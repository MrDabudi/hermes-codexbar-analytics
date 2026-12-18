"""Проверяем аргументы шага CodeQL без компиляции и запуска приложения."""

import pathlib
import subprocess
import tempfile
import unittest

from test_delivery import step

ROOT = pathlib.Path(__file__).resolve().parents[2]


class SwiftCodeQL(unittest.TestCase):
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
