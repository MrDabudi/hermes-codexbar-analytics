"""Проверить обнаружение именно временной карточки, не запускать запросы и вход."""

import shutil
import subprocess
import tempfile
from pathlib import Path

CLI = Path("/Applications/CodexBar.app/Contents/Helpers/CodexBarCLI")
SOURCE = Path(__file__).resolve().parents[1] / "frontend/codexbar/hermes-analytics.js"


def main():
    if not CLI.is_file():
        raise SystemExit("CodexBarCLI не найден. Проверка не выполнена.")
    with tempfile.TemporaryDirectory(prefix="ha-codexbar-") as home:
        root = Path(home).resolve()
        dest = root / ".config/codexbar/providers" / SOURCE.name
        dest.parent.mkdir(parents=True, mode=0o700)
        shutil.copyfile(SOURCE, dest)
        result = subprocess.run(
            [CLI, "plugins", "list"],
            env={
                "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
                "HOME": str(root),
                "CFFIXED_USER_HOME": str(root),
                "XDG_CONFIG_HOME": str(root / ".config"),
                "TMPDIR": str(root),
            },
            cwd=root,
            check=False,
            capture_output=True,
            text=True,
            input="",
            timeout=20,
        )
        expected = ["hermes-analytics", "Hermes Analytics", str(dest)]
        rows = [line.split("\t") for line in result.stdout.splitlines() if line.strip()]
        if result.returncode or rows != [expected]:
            raise SystemExit(
                "Нет единственной карточки из временного каталога. Не используйте рабочий профиль."
            )
        print("CodexBarCLI: hermes-analytics из временного каталога — OK")


if __name__ == "__main__":
    main()
