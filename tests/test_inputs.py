"""CLI проверок поставки: неподходящие входы отклоняются до чтения и запуска."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class PackageInputs(unittest.TestCase):
    def rejected(self, script, cwd, args, message):
        result = subprocess.run(
            [sys.executable, "-IB", ROOT / "tests" / script, *args],
            cwd=cwd,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, "")
        self.assertEqual(result.stderr.strip(), message)

    def test_package_only_accepts_the_current_build(self):
        with tempfile.TemporaryDirectory() as tmp:
            other = Path(tmp) / "other.tar.gz"
            other.touch()
            for args in ([], [other], [other, other]):
                with self.subTest(args=args):
                    self.rejected("package.py", ROOT, args, "Ожидается архив текущей сборки в out/.")

    def test_usage_does_not_take_a_binary_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            other = Path(tmp) / "other"
            other.touch()
            self.rejected("usage.py", tmp, [other], "Запустите через tests/package.py без -O.")

    def test_usage_refuses_links_in_package(self):
        for link in (
            "rc",
            "rc/app",
            "rc/app/hermes-analytics",
            "rc/app/pricing-routes.json",
            "rc/app/web",
            "rc/app/web/index.html",
        ):
            with self.subTest(link=link), tempfile.TemporaryDirectory() as tmp:
                base = Path(tmp)
                app = base / "rc/app"
                (app / "web").mkdir(parents=True)
                for name in ("hermes-analytics", "pricing-routes.json", "web/index.html"):
                    (app / name).touch()
                target = (base / link).rename(base / "original")
                (base / link).symlink_to(target)
                self.rejected("usage.py", tmp, [], "Нет обычных файлов комплекта rc.")
