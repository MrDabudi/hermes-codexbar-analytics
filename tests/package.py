import hashlib
import http.client
import json
import pathlib
import plistlib
import re
import socket
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
from contextlib import closing

P = pathlib.Path
root = P(__file__).resolve().parents[1]
if not __debug__ or P.cwd() != root or not (root / "backend/Cargo.lock").is_file():
    sys.exit("Запустите из корня проекта без -O.")
rev = subprocess.check_output(["git", "rev-parse", "--short=12", "HEAD"], text=True).strip()
if not re.fullmatch(r"[0-9a-f]{12,64}", rev):
    sys.exit("Не определена ревизия сборки.")
expected = f"out/hermes-analytics-v2-{rev}-arm64.tar.gz"
artifact = root / expected
if sys.argv[1:] != [expected]:
    sys.exit("Ожидается архив текущей сборки в out/.")
if artifact.parent.is_symlink() or artifact.is_symlink() or not artifact.is_file():
    sys.exit("Нет обычного файла архива в out/.")
with tempfile.TemporaryDirectory() as name:
    tmp = P(name)
    home = tmp / "home"
    home.mkdir(mode=0o700)
    src = home / ".hermes"
    src.mkdir(mode=0o700)
    env = {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(home),
        "CFFIXED_USER_HOME": str(home),
        "TMPDIR": str(tmp),
        "HERMES_HOME": str(src),
    }
    with tarfile.open(artifact, "r:gz") as archive:
        for member in archive:
            path = P(member.name)
            if (
                not path.is_relative_to("rc")
                or ".." in path.parts
                or not (member.isdir() or member.isfile())
            ):
                sys.exit("Неверная структура комплекта rc.")
        archive.extractall(tmp, filter="data")
    rc = tmp / "rc"
    app = rc / "app"
    base = home / "Library/Application Support/Hermes Analytics v2"

    def run(*cmd):
        x = subprocess.run(cmd, cwd=rc, env=env, check=False, capture_output=True, text=True, timeout=25)
        if x.returncode:
            raise ValueError((x.returncode, x.stderr[:260], x.stdout[:120]))
        return x.stdout

    def manage(*args):
        return run(rc / "manage.command", *args)

    files = {f.relative_to(rc).as_posix() for f in rc.rglob("*") if f.is_file()}
    manifest = {line.split("  ", 1)[1] for line in (rc / "SHA256SUMS").read_text().splitlines()}
    assert files == manifest | {"SHA256SUMS"}
    run("shasum", "-a", "256", "-c", "SHA256SUMS")
    assert (rc / "manage.command").read_bytes() == (root / "scripts/manage.command").read_bytes()
    assert (rc / "README.md").read_bytes() == (root / "docs/installation.md").read_bytes()
    assert b"axum" in (app / "RUST-NOTICES.txt").read_bytes()
    assert b"react-dom" in (app / "web/assets/licenses.txt").read_bytes()
    assert not any(f.is_symlink() for f in rc.rglob("*"))
    assert (rc / "hermes-analytics.js").read_bytes() == (
        root / "frontend/codexbar/hermes-analytics.js"
    ).read_bytes()
    assert (app / "pricing-routes.json").read_bytes() == (root / "backend/pricing-routes.json").read_bytes()
    for bin in ["hermes-analytics", "confirm-owner"]:
        run("codesign", "--verify", app / bin)
    assert "команды:" in manage().lower() and not base.exists()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    with closing(sqlite3.connect(src / "state.db")) as db, db:
        db.executescript(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, started_at REAL, model TEXT, billing_provider TEXT, input_tokens INTEGER, output_tokens INTEGER); INSERT INTO sessions VALUES('x','cli',unixepoch()-1,'test','test',120,5);"
        )
    # Отчёт без веб-сервера: запуск отдельного бинарника, без установки и привязки.
    raw = run(
        app / "hermes-analytics",
        "--report",
        "--state",
        tmp / "console",
        "--root",
        src,
        "--feeds",
        app / "pricing-routes.json",
        "--period",
        "all",
        "--json",
    )
    report = json.loads(raw)
    assert report["summary"]["total"] == 125 and report["quality"]["api"] == "unknown"
    assert not (tmp / "console/card").exists() and not base.exists()
    empty = subprocess.run(
        [app / "hermes-analytics", "--report", "--state", tmp / "missing", "--root", tmp / "absent"],
        cwd=rc,
        env=env,
        capture_output=True,
        timeout=15,
        check=False,
    )
    assert empty.returncode != 0 and not empty.stdout and b"--root" in empty.stderr
    print("local report without HTTP: OK")
    manage("install", str(port))
    print("installed separately")
    assert not (home / "Library/LaunchAgents").exists()

    def arguments():
        spec = plistlib.loads((base / "job.plist").read_bytes())
        assert spec["Label"] == "local.hermes-analytics-v2"
        args = spec["ProgramArguments"]
        assert args[2] == str(port)
        assert P(args[0]).is_relative_to(base)
        assert P(args[4]) == base / "state"
        return args

    args = arguments()
    assert not (base / "state").exists()
    with subprocess.Popen(
        [rc / "manage.command", "start"], env=env, cwd=rc, stdout=subprocess.PIPE, text=True
    ) as proc:
        try:
            assert proc.stdout is not None
            assert proc.stdout.readline().strip() == f"http://127.0.0.1:{port}"
            info = manage("doctor")
            assert '"ready":true' in info
            with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=4)) as c:
                c.request(
                    "GET",
                    "/api/v1/codexbar?period=all",
                    headers={"Authorization": "Bearer " + (base / "state/card").read_text().strip()},
                )
                resp = c.getresponse()
                assert resp.status == 200 and json.load(resp)["summary"]["total"] == 125
                c.request("GET", "/")
                assert c.getresponse().read() == (app / "web/index.html").read_bytes()
            print("staged plist program, doctor, 125 tokens, static web: OK")
            previous = (base / "job.plist").read_bytes()
            for action in ["update", "uninstall"]:
                x = subprocess.run(
                    [rc / "manage.command", action],
                    cwd=rc,
                    env=env,
                    check=False,
                    capture_output=True,
                    text=True,
                    timeout=12,
                )
                assert x.returncode != 0 and "v2.lock" in x.stderr, (action, x.returncode, x.stderr[:80])
                assert (base / "job.plist").read_bytes() == previous
            print("live maintenance rejected")
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=5)

    def stamps():
        return {
            p.relative_to(base): hashlib.sha256(p.read_bytes()).digest()
            for p in [base / "state/card", base / "state/history.sqlite", base / "pricing-routes.json"]
        }

    original = stamps()
    manage("update")
    assert arguments()[0] != args[0] and original == stamps()
    manage("uninstall")
    assert not base.exists()
    retired = list(base.parent.glob("*.retired.*/installation"))
    assert len(retired) == 1
    assert all(hashlib.sha256((retired[0] / p).read_bytes()).digest() == x for p, x in original.items())
    print("update and offline retirement preserve history, card, config")
    assert not (home / "Library/LaunchAgents").exists()
    print("synthetic lifecycle complete")
    subprocess.run([sys.executable, "-IB", root / "tests/usage.py"], cwd=tmp, env=env, check=True)
