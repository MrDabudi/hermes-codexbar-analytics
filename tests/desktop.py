"""Проверки macOS на собственном источнике и только с отдельной папкой состояния."""

import argparse
import pathlib
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
from contextlib import closing

ROOT = pathlib.Path(__file__).resolve().parents[1]


def seed(home):
    profile = home / ".hermes"
    profile.mkdir(mode=0o700)
    with closing(sqlite3.connect(profile / "state.db")) as db:
        db.executescript("""
        CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, started_at REAL, model TEXT,
          billing_provider TEXT, input_tokens INTEGER, output_tokens INTEGER);
        INSERT INTO sessions VALUES('x','cli',unixepoch()-1,'test','test',120,5);
        """)
    return profile / "state.db"


def service_checks(helpers, resources, *, window=False, snapshot=None):
    with tempfile.TemporaryDirectory() as tmp, socket.socket() as occupied:
        home = pathlib.Path(tmp)
        env = {"HOME": tmp, "CFFIXED_USER_HOME": tmp, "TMPDIR": tmp, "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"}
        source = seed(home)
        before = source.read_bytes()
        occupied.bind(("127.0.0.1", 0))
        occupied.listen()
        with socket.socket() as free:
            free.bind(("127.0.0.1", 0))
            port = free.getsockname()[1]
        test = home / "desktop-checks"
        if window:
            # Only the isolated test server sees this stand-in for the macOS prompt.
            sandbox = home / "helpers"
            sandbox.mkdir(mode=0o700)
            shutil.copy2(helpers / "hermes-analytics", sandbox / "hermes-analytics")
            prompt = sandbox / "confirm-owner"
            prompt.write_text('''#!/bin/sh
set -eu
test "$#" = 1
case "$1" in ????-????-????) ;; *) exit 2 ;; esac
printf 'confirm\\n' >> "${0%/*}/calls"
if [ -f "${0%/*}/decline" ]; then
  mv "${0%/*}/decline" "${0%/*}/declined"
  exit 1
fi
sleep 1
''')
            prompt.chmod(0o700)
            helpers = sandbox
        checks = ["desktop/Identity.swift", "desktop/Window.swift", "tests/WindowChecks.swift"] if window else ["tests/ServiceChecks.swift"]
        subprocess.run([
            "xcrun", "swiftc", "-warnings-as-errors", "-target", "arm64-apple-macosx14.0",
            "-module-cache-path", str(home / "swift"), "desktop/Policy.swift", "desktop/Service.swift",
            *checks, "-o", test,
        ], cwd=ROOT, env=env, timeout=150, check=True)
        extra = [snapshot.resolve()] if snapshot and window else []
        command = [test, home, helpers, resources, str(port), str(occupied.getsockname()[1])]
        if window:
            reference = home / "Library/Application Support/Hermes Analytics v2" / f"desktop-{port}.sealed"
            for phase, count in [("first", 1), ("reopen", 1), ("retry", 3)]:
                if phase == "retry":
                    (helpers / "decline").touch(exist_ok=False)
                subprocess.run([*command, phase, *(extra if phase == "first" else [])],
                               cwd=home, env=env, timeout=60, check=True)
                assert (helpers / "calls").read_text().splitlines() == ["confirm"] * count, phase
                if phase == "first" and reference.exists():
                    assert not reference.is_symlink() and reference.stat().st_mode & 0o777 == 0o600
                    assert reference.stat().st_nlink == 1
                    # Отдельная проверка: ссылка даже на правильный файл не даёт вход.
                    backup = reference.rename(home / "synthetic-reference")
                    reference.symlink_to(backup)
                    subprocess.run([*command, "unsafe"], cwd=home, env=env, timeout=60, check=True)
                    assert reference.is_symlink() and (helpers / "calls").read_text().splitlines() == ["confirm"]
                    reference.unlink()
                    backup.rename(reference)
                if phase == "reopen":
                    assert not reference.exists() and not reference.is_symlink()
        else:
            subprocess.run(command, cwd=home, env=env, timeout=60, check=True)
        assert source.read_bytes() == before
        assert not (home / "Library/LaunchAgents").exists()
        occupied.setblocking(False)
        try:
            occupied.accept()
        except BlockingIOError:
            pass
        else:
            raise AssertionError("Клиент обратился к постороннему слушателю")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Запустите без -O")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helpers", type=pathlib.Path)
    parser.add_argument("resources", type=pathlib.Path)
    parser.add_argument("--window", action="store_true")
    parser.add_argument("--snapshot", type=pathlib.Path)
    args = parser.parse_args()
    service_checks(args.helpers.resolve(strict=True), args.resources.resolve(strict=True),
                   window=args.window, snapshot=args.snapshot)
