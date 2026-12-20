"""Изолированный тест поставляемой службы на зафиксированном синтетическом эталоне."""

import datetime as dt
import hashlib
import http.client
import json
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time
from contextlib import closing
from decimal import Decimal
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/usage.json"


def seed(path, count, now):
    path.parent.mkdir(parents=True, exist_ok=True)
    with closing(sqlite3.connect(path)) as db, db:
        db.executescript("""
        CREATE TABLE sessions(id TEXT PRIMARY KEY, source TEXT, model TEXT, billing_provider TEXT,
          billing_mode TEXT, started_at REAL, ended_at REAL, input_tokens INTEGER, output_tokens INTEGER,
          cache_read_tokens INTEGER, cache_write_tokens INTEGER, reasoning_tokens INTEGER, api_call_count INTEGER,
          tool_call_count INTEGER, project_id TEXT, cwd TEXT, parent_session_id TEXT, end_reason TEXT, model_config TEXT);
        CREATE TABLE messages(content TEXT); INSERT INTO messages VALUES('NEVER-COPY');
        """)
        db.executemany(
            "INSERT INTO sessions VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (
                (
                    f"test-{i}",
                    "cli",
                    f"new-{i % 3}",
                    f"test-{i % 2}",
                    "api",
                    now - 86400 * (i % 48),
                    None,
                    1000 + i,
                    60 + i,
                    2000,
                    0,
                    20,
                    2,
                    1,
                    str(i % 7 + 1),
                    None,
                    None,
                    None,
                    None,
                )
                for i in range(count)
            ),
        )


def digest(file):
    return hashlib.sha256(file.read_bytes()).digest()


def money(value):
    if value is None:
        return None
    if not isinstance(value, str):
        raise TypeError(f"money type: {type(value).__name__}")
    number = Decimal(value)
    if not number.is_finite():
        raise AssertionError("non-finite money")
    return number


def compare(expected, received, today):
    for key in (
        "total",
        "input",
        "output",
        "uncached",
        "reasoning",
        "read",
        "write",
        "calls",
        "sessions",
        "created",
        "projects",
        "profiles",
        "priced",
        "api",
        "api_read",
        "api_output",
        "api_uncached",
    ):
        left, right = expected["summary"][key], received["summary"][key]
        if key == "api" or key.startswith("api_"):
            left, right = money(left), money(right)
        assert left == right, (key, left, right)
    for group in ("daily", "providers", "models"):
        # В эталоне дата задана смещением от сегодняшней даты UTC, суммы остаются десятичными.
        def project(values):
            return sorted((name, total, priced, money(api)) for name, total, priced, api in values)

        actual = [
            (
                (today - dt.date.fromisoformat(x["date"])).days if group == "daily" else x["name"],
                x["total"],
                x["priced"],
                x["api"],
            )
            for x in received[group]
        ]
        assert project(expected[group]) == project(actual), group


def main():
    work = Path.cwd()
    app = work / "rc/app"
    binary = app / "hermes-analytics"
    folders = (work / "rc", app, app / "web")
    inputs = (binary, app / "pricing-routes.json", app / "web/index.html")
    if work.stat().st_mode & 0o077 or any(p.is_symlink() or not p.is_dir() for p in folders):
        sys.exit("Нет обычных файлов комплекта rc.")
    if any(p.is_symlink() or not p.is_file() for p in inputs):
        sys.exit("Нет обычных файлов комплекта rc.")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        state = root / "candidate"
        src = root / "source"
        now = int(time.time())
        today = dt.datetime.fromtimestamp(now, dt.UTC).date()
        reference = json.loads(FIXTURE.read_text())
        files = [src / "state.db", src / "profiles" / "nested" / "state.db"]
        for path, n in zip(files, (2600, 400), strict=True):
            seed(path, n, now)
        original = [digest(file) for file in files]
        cfg = {
            "language": "ru",
            "interval": 45,
            "period": "7d",
            "roots": [],
            "projects": [],
            "subscriptions": [],
            "timezone": "UTC",
            "catalog_days": 0,
            "prices": [
                {
                    "provider": f"test-{i}",
                    "model": f"new-{j}",
                    "start": "2020-01-01",
                    "rates": [str(i + 1), "10", "0.12", "0.65"],
                }
                for i in range(2)
                for j in range(2)
            ],
        }
        state.mkdir(mode=0o700)
        file = state / "settings.json"
        file.write_text(json.dumps(cfg))
        file.chmod(0o600)
        start = time.monotonic()
        with subprocess.Popen(
            [
                binary,
                "--root",
                src,
                "--state",
                state,
                "--feeds",
                app / "pricing-routes.json",
                "--assets",
                app / "web",
                "--port",
                "0",
            ],
            text=True,
            stdout=subprocess.PIPE,
            env={"HOME": tmp, "CFFIXED_USER_HOME": tmp, "TMPDIR": tmp, "PATH": "/usr/bin:/bin"},
        ) as server:
            try:
                assert server.stdout is not None
                url = urlsplit(server.stdout.readline().strip())
                assert url.hostname == "127.0.0.1" and url.port
                header = {"Authorization": "Bearer " + (state / "card").read_text().strip()}
                with closing(http.client.HTTPConnection(url.hostname, url.port, timeout=15)) as conn:

                    def request(path, headers=None, status=200):
                        conn.request("GET", path, headers=headers or {})
                        resp = conn.getresponse()
                        body = resp.read()
                        assert resp.status == status and b"NEVER-COPY" not in body, (status, resp.status)
                        return body

                    assert json.loads(request("/health"))["ready"]
                    cold = time.monotonic() - start
                    assert request("/") == (app / "web/index.html").read_bytes()
                    request("/api/v1/summary", header, 401)
                    request("/api/v1/settings", header, 401)
                    request("/api/v1/codexbar", None, 401)
                    periods = ("today", "7d", "30d", "all")
                    for period in periods:
                        got = json.loads(request("/api/v1/codexbar?period=" + period, header))
                        if dt.datetime.now(dt.UTC).date() != today:
                            raise RuntimeError("Дата UTC сменилась во время прогона. Повторите тест.")
                        compare(reference[period], got, today)
                        print(period, got["summary"]["total"], got["summary"]["api"], "match")
                    durations = []
                    for i in range(100):
                        started = time.monotonic()
                        request("/api/v1/codexbar?period=" + periods[i % len(periods)], header)
                        durations.append(1000 * (time.monotonic() - started))
                    rss = int(
                        subprocess.check_output(["ps", "-o", "rss=", "-p", str(server.pid)], text=True)
                    )
                    print(
                        f"3000 rows; cold {cold:.3f}s; cached p95 {statistics.quantiles(durations, n=20)[18]:.2f}ms; RSS {rss / 1024:.1f}MiB"
                    )
            finally:
                if server.poll() is None:
                    server.terminate()
                    server.wait(timeout=10)
        assert original == [digest(file) for file in files]
        print("source SHA-256 unchanged; 2 profiles; exits cleanly")


if __name__ == "__main__":
    if not __debug__ or len(sys.argv) != 1:
        sys.exit("Запустите через tests/package.py без -O.")
    main()
