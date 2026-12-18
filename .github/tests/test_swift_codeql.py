"""Проверяем аргументы шага CodeQL без компиляции и запуска приложения."""

import pathlib
import subprocess
import tempfile
import unittest

from test_delivery import step

ROOT = pathlib.Path(__file__).resolve().parents[2]


class SwiftCodeQL(unittest.TestCase):
    def compile_step(self, status):
        script = step("codeql.yml", "xcrun swiftc")
        with tempfile.TemporaryDirectory() as tmp:
            return subprocess.run(
                ["/bin/bash", "-ec", 'xcrun() { printf "%s\\n" "$*"; return "$STATUS"; }\n' + script],
                cwd=ROOT, env={"PATH": tmp, "RUNNER_TEMP": tmp, "STATUS": str(status)},
                capture_output=True, text=True, timeout=10, check=False,
            )

    def test_compiles_all_production_sources_in_one_invocation(self):
        result = self.compile_step(0)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(result.stdout.splitlines()), 1)
        args = result.stdout.split()
        self.assertEqual(args[0], "swiftc")
        self.assertEqual([a for a in args if a.startswith("-O")], ["-Onone"])
        self.assertIn("-whole-module-optimization", args)
        self.assertIn("-parse-as-library", args)
        self.assertEqual(args[args.index("-D") + 1], "AS_LIBRARY")
        self.assertCountEqual(
            [a for a in args if a.endswith(".swift")],
            [str(p.relative_to(ROOT)) for path in ("desktop", "backend/macos", "scripts")
             for p in (ROOT / path).glob("*.swift")],
        )

    def test_compiler_failure_stops_analysis(self):
        self.assertNotEqual(self.compile_step(42).returncode, 0)

    def test_library_switch_only_removes_the_two_entry_point_attributes(self):
        for path, build in [("backend/macos/confirm-owner.swift", "scripts/package-macos.sh"),
                            ("scripts/icon.swift", "scripts/build-desktop.sh")]:
            with self.subTest(source=path):
                source = (ROOT / path).read_text()
                self.assertEqual(source.count("#if"), 1)
                self.assertIn("#if !AS_LIBRARY\n@main\n#endif", source)
                self.assertIn("static func main()", source)
                invocation, = [line for line in (ROOT / build).read_text().splitlines() if path in line]
                self.assertNotIn("AS_LIBRARY", invocation)
                self.assertIn("-parse-as-library", invocation)
