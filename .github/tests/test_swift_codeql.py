"""Проверяем аргументы шага CodeQL без компиляции и запуска приложения."""

import pathlib
import shlex
import subprocess
import tempfile
import unittest

from test_delivery import step

ROOT = pathlib.Path(__file__).resolve().parents[2]


class SwiftCodeQL(unittest.TestCase):
    def test_swift_pr_requests_file_coverage_at_init(self):
        workflow = (ROOT / ".github/workflows/codeql.yml").read_text()
        init, = [s for s in workflow.split("\n      - ") if "uses: github/codeql-action/init@" in s]
        self.assertIn(
            "        env:\n          CODEQL_ACTION_FILE_COVERAGE_ON_PRS: ${{ matrix.language == 'swift' }}\n",
            init,
        )

    def compile_step(self, fail_at=0):
        script = step("codeql.yml", "xcrun swiftc")
        # Учитываем границы аргументов даже в пути с пробелами.
        record = r'''calls=0
xcrun() {
    calls=$((calls+1))
    printf '%s\t' "$@"
    printf '\n'
    if [[ $calls == "$FAIL_AT" ]]; then return 42; fi
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            return subprocess.run(
                ["/bin/bash", "-ec", record + script],
                cwd=ROOT, env={"PATH": tmp, "RUNNER_TEMP": tmp + "/output path", "FAIL_AT": str(fail_at)},
                capture_output=True, text=True, timeout=10, check=False,
            )

    def test_cross_compiles_all_production_sources_and_checks_each_output(self):
        result = self.compile_step()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = [line.rstrip("\t").split("\t") for line in result.stdout.splitlines()]
        builds = [args for args in calls if args[0] == "swiftc"]
        self.assertEqual(len(builds), 3)
        outputs = set()
        for args in builds:
            self.assertEqual(args[args.index("-target") + 1], "arm64-apple-macosx14.0")
            outputs.add(args[args.index("-o") + 1])
        self.assertEqual(len(outputs), 3)
        self.assertCountEqual([args for args in calls if args[0] != "swiftc"],
                              [["lipo", path, "-verify_arch", "arm64"] for path in outputs])
        self.assertCountEqual(
            [a for args in builds for a in args if a.endswith(".swift")],
            [str(p.relative_to(ROOT)) for path in ("desktop", "backend/macos", "scripts")
             for p in (ROOT / path).glob("*.swift")],
        )
        self.assertCountEqual(
            [shlex.split(line)[-1] for line in result.stderr.splitlines()
             if line.startswith("Swift desktop: ")],
            [a for args in builds for a in args if a.startswith("desktop/") and a.endswith(".swift")],
        )

    def test_failure_at_any_stage_stops_the_step(self):
        for position in range(1, 7):
            with self.subTest(position=position):
                result = self.compile_step(fail_at=position)
                self.assertEqual(result.returncode, 42, result.stderr)
                self.assertEqual(len(result.stdout.splitlines()), position)

    def test_only_the_scanner_uses_intel(self):
        workflows = ROOT / ".github/workflows"
        self.assertIn("matrix.language == 'swift' && 'macos-26-intel' || 'ubuntu-24.04'",
                      (workflows / "codeql.yml").read_text())
        self.assertIn("runs-on: macos-26\n", (workflows / "build.yml").read_text())
