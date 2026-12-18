import os
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]


class FastProfile(unittest.TestCase):
    def run_check(self, *args):
        # Оба штатных скрипта и ветвление внутри Compose, но без реальных контейнеров и загрузок.
        with tempfile.TemporaryDirectory() as tmp:
            probe = pathlib.Path(tmp) / "probe.sh"
            probe.write_text('''
set -eu
cargo() { echo "cargo $*"; }
pnpm() { echo "pnpm $*"; }
node() { echo "node $*"; }
docker() {
  case "$*" in
    "context show") echo default ;;
    "context inspect "*) echo unix:///fixture ;;
    *" build --quiet rust web") echo build ;;
    *" run --rm "*)
      while [ "$1" != sh ]; do shift; done
      shift 2
      bash -ec "$@" ;;
    *) return 1 ;;
  esac
}
''')
            env = {"PATH": os.defpath, "BASH_ENV": str(probe), "COMPOSE_PROJECT_NAME": "fixture"}
            return subprocess.run(
                ["bash", "scripts/check.sh", *args], cwd=ROOT, env=env,
                capture_output=True, text=True, timeout=15, check=False,
            )

    def test_fast_keeps_build_and_tests_without_browser(self):
        full = self.run_check()
        self.assertEqual(full.returncode, 0, full.stderr)
        self.assertIn("node tests/live.mjs", full.stdout)
        fast = self.run_check("--fast")
        self.assertEqual(fast.returncode, 0, fast.stderr)
        for command in ["cargo test --locked", "cargo clippy", "cargo fmt", "pnpm check"]:
            self.assertIn(command, fast.stdout)
        self.assertEqual(fast.stdout, full.stdout.split("pnpm browser:install")[0])

    def test_unknown_profile_fails_before_build(self):
        for args in [("--fas",), ("--fast", "extra")]:
            with self.subTest(args=args):
                result = self.run_check(*args)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, "")
