"""Проверка готового образа в изоляции. Никаких пользовательских профилей."""

import json
import os
import pathlib
import sqlite3
import subprocess
import tempfile
from contextlib import closing

root = pathlib.Path(__file__).resolve().parents[1]
if not __debug__:
    raise SystemExit("Запустите без -O.")

with tempfile.TemporaryDirectory() as name:
    work = pathlib.Path(name)
    source = work / "тестовый профиль"
    source.mkdir(mode=0o700)
    scratch = work / "scratch"
    scratch.mkdir(mode=0o700)
    env = dict(os.environ, HERMES_HOME=str(source), TMPDIR=str(scratch))

    def run(*args, ok=True, **extra):
        x = subprocess.run(
            ["bash", "docker/report.sh", *args],
            env={**env, **extra},
            cwd=root,
            capture_output=True,
            timeout=60,
            text=True,
            check=False,
        )
        assert (x.returncode == 0) == ok, (x.returncode, x.stderr[:350])
        assert "NOT-FOR-OUTPUT" not in x.stdout + x.stderr
        assert not list(scratch.iterdir()), "Осталась временная копия профиля"
        if not ok:
            assert not x.stdout
        return x.stdout

    run("--json", ok=False)
    assert not (source / "state.db").exists()
    db_path = source / "state.db"
    with closing(sqlite3.connect(db_path)) as db:
        db.executescript(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;"
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, started_at REAL, model TEXT, "
            "billing_provider TEXT, input_tokens INTEGER, output_tokens INTEGER);"
            "CREATE TABLE messages(content TEXT); INSERT INTO messages VALUES('NOT-FOR-OUTPUT');"
            "INSERT INTO sessions VALUES('x','cli',unixepoch()-1,'test','test',120,5);"
        )
        wal = source / "state.db-wal"
        assert wal.stat().st_size > 0
        before = db_path.read_bytes(), wal.read_bytes()
        for _ in range(2):
            report = json.loads(run("--period", "all", "--json"))
            assert report["summary"]["total"] == 125 and report["summary"]["api"] is None
            assert report["quality"]["sources"] == "exact" and report["period"] == "all"
        assert "125" in run("--period", "7d")
        run("--port", "12345", ok=False)
        run("--json", ok=False, DOCKER_HOST="tcp://127.0.0.1:1")
        assert (db_path.read_bytes(), wal.read_bytes()) == before
        db.execute("UPDATE sessions SET input_tokens=130")
        db.commit()
        assert json.loads(run("--json"))["summary"]["total"] == 135
    # После закрытия соединения SQLite сохраняет режим WAL даже без боковых файлов.
    assert json.loads(run("--period", "all", "--json"))["summary"]["total"] == 135
    assert not list(source.glob("state.db-*"))
    with tempfile.TemporaryDirectory(dir=work) as private:
        hidden = pathlib.Path(private) / "unrelated"
        hidden.write_text("NOT-FOR-OUTPUT")
        wal.symlink_to(hidden)
        run("--json", ok=False)
        wal.unlink()
        wal.touch()
        run("--json", ok=False)
        assert hidden.read_text() == "NOT-FOR-OUTPUT"
    print("Docker: live + closed WAL, repeat, JSON, refresh, original DB, unsafe sides rejected: OK")
