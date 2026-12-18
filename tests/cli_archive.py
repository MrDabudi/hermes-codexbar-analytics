"""Испытать распакованный CLI без интерфейса, рабочего профиля и сетевых сервисов."""

import hashlib
import json
import os
import pathlib
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
from contextlib import closing


def verify(artifact, version, image=None):
    if not __debug__:
        raise SystemExit("Запустите без -O")
    with tempfile.TemporaryDirectory() as directory, tarfile.open(artifact, "r:gz") as tar:
        work = pathlib.Path(directory)
        expected = {"hermes-analytics", "bin/hermes-analytics", "LICENSE", "README.md", "pricing-routes.json"}
        expected.add("RUST-NOTICES.txt")
        assert len(tar.getnames()) == len(expected) + 1
        assert set(tar.getnames()) == {"hermes-analytics/" + k for k in expected | {"SHA256SUMS"}}
        assert all(t.isfile() and not t.uname and not t.gname and t.uid == t.gid == 0 for t in tar)
        dest = work / "Новая версия"
        tar.extractall(dest, filter="data")
        base = dest / "hermes-analytics"
        assert b"axum" in (base / "RUST-NOTICES.txt").read_bytes()
        checks = (base / "SHA256SUMS").read_text().splitlines()
        assert checks == [f"{hashlib.sha256((base / name).read_bytes()).hexdigest()}  {name}" for name in sorted(expected)]
        profile = work / "profile"
        profile.mkdir()
        source = profile / "state.db"
        with closing(sqlite3.connect(source)) as db:
            db.executescript("""
            CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, started_at REAL, model TEXT,
              billing_provider TEXT, input_tokens INTEGER, output_tokens INTEGER);
            CREATE TABLE messages(content TEXT); INSERT INTO messages VALUES('NOT-FOR-OUTPUT');
            INSERT INTO sessions VALUES('x','cli',unixepoch()-1,'demo','demo',120,5);
            """)
        before = source.read_bytes()
        state = work / "history"
        state.mkdir(mode=0o700)
        cmd = [str(base / "hermes-analytics")]
        env = {"PATH": os.defpath, "HOME": directory, "HERMES_HOME": str(profile), "HCA_STATE_DIR": str(state)}
        if image:
            # Не исполняем код в проверяющем runner за пределами контейнера другой архитектуры.
            cmd = [
                "docker", "run", "--rm", "--network=none", "--pull=never", "--read-only", "--log-driver=none",
                "--security-opt=no-new-privileges", "--cap-drop=ALL", "--user", f"{os.getuid()}:{os.getgid()}",
                "--mount", f"type=bind,source={base},target=/cli,readonly",
                "--mount", f"type=bind,source={profile},target=/input,readonly",
                "--mount", f"type=bind,source={state},target=/history",
                "--tmpfs", "/tmp:rw,noexec,nosuid,nodev,mode=1777", "-e", "HOME=/tmp", "-e", "HERMES_HOME=/input",
                "-e", "HCA_STATE_DIR=/history", "--entrypoint", "/cli/hermes-analytics", image,
            ]

        def run(*args, ok=True):
            p = subprocess.run(cmd + list(args), env=os.environ if image else env, cwd=work,
                               capture_output=True, timeout=45, text=True, check=False)
            assert (p.returncode == 0) == ok, (p.returncode, p.stderr[:220])
            assert "NOT-FOR-OUTPUT" not in p.stdout + p.stderr
            return p.stdout

        assert run("--version").strip() == f"Hermes Analytics {version}"
        assert "--json" in run("--help")
        assert "125" in run("--period", "7d")
        for _ in range(2):
            data = json.loads(run("--json", "--period", "all"))
            assert data["summary"]["total"] == 125 and data["summary"]["api"] is None
            assert data["quality"]["sources"] == "exact"
        assert not run("--port", "18765", ok=False)
        assert (state / "history.sqlite").is_file() and not (state / "card").exists()
        if not image and sys.platform == "darwin":
            # Общий state приложения не должен подбирать другой профиль из окружения.
            desktop = work / "Library/Application Support/Hermes Analytics v2"
            desktop.mkdir(parents=True, mode=0o700)
            (desktop / "desktop.json").write_text(json.dumps({"profile": str(profile), "port": 18765}))
            (desktop / "pricing-routes.json").write_bytes((base / "pricing-routes.json").read_bytes())
            other = work / "different"
            other.mkdir()
            (other / "state.db").write_bytes(before)
            with closing(sqlite3.connect(other / "state.db")) as db:
                db.execute("UPDATE sessions SET id='y', input_tokens=451")
                db.commit()
            # Отдельный каталог разрешает другой источник. Общий — только сохранённый профиль.
            env["HERMES_HOME"] = str(other)
            env["HCA_STATE_DIR"] = str(work / "independent")
            assert json.loads(run("--period", "all", "--json"))["summary"]["total"] == 456
            shared = desktop / "state"
            first = desktop / "StaTE"
            env["HCA_STATE_DIR"] = str(first)
            if (desktop / "DESKTOP.JSON").exists():
                assert not run("--period", "all", ok=False)
            else:
                assert json.loads(run("--period", "all", "--json"))["summary"]["total"] == 456
                assert (first / "history.sqlite").is_file()
            assert not shared.exists()
            alias = work / "app-alias"
            alias.symlink_to(desktop, target_is_directory=True)
            paths = [str(shared), f"{desktop}//state", f"{desktop}/./state/", str(alias / "state")]
            for path in paths:
                env["HCA_STATE_DIR"] = path
                assert not run("--period", "all", ok=False)
                assert not shared.exists()
            del env["HERMES_HOME"]
            assert json.loads(run("--period", "all", "--json"))["summary"]["total"] == 125
            history = shared / "history.sqlite"
            original = history.read_bytes()
            env["HERMES_HOME"] = str(other)
            # На чувствительном к регистру томе новый STATE независим от существующего state.
            capital = desktop / "STATE"
            env["HCA_STATE_DIR"] = str(capital)
            if capital.exists():
                assert capital.samefile(shared)
                assert not run("--period", "all", ok=False)
            else:
                assert json.loads(run("--period", "all", "--json"))["summary"]["total"] == 456
                assert (capital / "history.sqlite").is_file() and not capital.samefile(shared)
            assert history.read_bytes() == original
            for path in paths + [f"{shared}/.", f"{shared}/../state"]:
                env["HCA_STATE_DIR"] = path
                assert not run("--period", "all", ok=False)
                assert history.read_bytes() == original
            env["HERMES_HOME"] = str(profile)
            env["HCA_ROUTES"] = str(desktop / "pricing-routes.json")
            for args in [("--root", str(other)), (f"--root={other}",)]:
                assert not run(*args, ok=False)
                assert history.read_bytes() == original
            assert json.loads(run("--period", "all", "--json"))["summary"]["total"] == 125
            print("CLI: shared desktop history, path aliases, different profile rejected: OK")
        assert before == source.read_bytes()
        print(f"{artifact.name}: version, checksums, text, JSON, repeat, DB unchanged, no HTTP: OK")


if __name__ == "__main__":
    verify(pathlib.Path(sys.argv[1]), *sys.argv[2:])
