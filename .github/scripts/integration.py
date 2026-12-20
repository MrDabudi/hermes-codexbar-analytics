"""Проверять именно push текущей integration, а не PR со схожим именем задания."""

import argparse
import json
import os
import re
import subprocess
import sys
import time


def single(response, key, field, value):
    rows = response[key]
    if len(rows) != response["total_count"]:
        raise ValueError("incomplete")
    match, = (row for row in rows if row[field] == value)
    return match


def current_push(repository, sha, get):
    runs = get(f"actions/runs?branch=integration&event=push&head_sha={sha}&per_page=100")
    if runs["total_count"] == 0 and runs["workflow_runs"] == []:
        return None  # Событие PR может стать видимым раньше push.
    run = single(runs, "workflow_runs", "path", ".github/workflows/ci.yml")
    if (run["event"] != "push" or run["repository"]["full_name"] != repository
            or run["head_repository"]["full_name"] != repository or run["head_branch"] != "integration"
            or run["head_sha"] != sha or type(run["id"]) is not int or type(run["run_attempt"]) is not int):
        raise ValueError("source")
    return run


def require_green(repository, sha, get, *, wait=False):
    if not re.fullmatch(r"[0-9a-f]{40}(?:[0-9a-f]{24})?", sha):
        raise ValueError("revision")
    # При обновлении открытого PR его проверка и push стартуют независимо.
    # Итоговое задание push появляется в API только после сборки.
    deadline = time.monotonic() + 600
    run = current_push(repository, sha, get)
    while wait and (run is None or run["status"] in ("requested", "pending", "queued", "in_progress")):
        if run is not None and run["conclusion"] is not None:
            raise ValueError("unexpected conclusion")
        if get("git/ref/heads/integration")["object"]["sha"] != sha:
            raise ValueError("stale push")
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("integration")
        attempt = (run["id"], run["run_attempt"]) if run is not None else None
        print(f"Ожидаем CI / integration для {sha[:12]} (осталось до {int(remaining)} с).", flush=True)
        time.sleep(min(15, remaining))
        run = current_push(repository, sha, get)
        if time.monotonic() >= deadline:
            raise TimeoutError("integration")
        if attempt is not None and (run is None or (run["id"], run["run_attempt"]) != attempt):
            raise ValueError("attempt")
    if run is None or run["status"] != "completed" or run["conclusion"] != "success":
        raise ValueError("push")
    jobs = get(f"actions/runs/{run['id']}/jobs?per_page=100")
    gate = single(jobs, "jobs", "name", "CI / integration")
    if (gate["head_branch"] != "integration" or gate["head_sha"] != sha
            or gate["status"] != "completed" or gate["conclusion"] != "success"):
        raise ValueError("integration")
    if gate["run_id"] != run["id"] or gate["run_attempt"] != run["run_attempt"]:
        raise ValueError("attempt")
    if get("git/ref/heads/integration")["object"]["sha"] != sha:
        raise ValueError("head")
    return run["id"]


def get(endpoint):
    response = subprocess.run(
        ["gh", "api", "--hostname", "github.com", "--method", "GET",
         f"repos/{os.environ['GITHUB_REPOSITORY']}/{endpoint}"],
        check=True, capture_output=True, timeout=30,
    )
    return json.loads(response.stdout)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wait", action="store_true", help="Дождаться push перед сборкой кандидата")
    args = parser.parse_args()
    try:
        run_id = require_green(os.environ["GITHUB_REPOSITORY"], os.environ["PR_HEAD_SHA"], get, wait=args.wait)
    except TimeoutError:
        sys.exit("Истекло время ожидания CI / integration. Проверьте запуск для этого SHA перед повтором PR.")
    except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError):
        sys.exit("Нет подтверждённого успешного push CI / integration для текущего SHA. "
                 "Проверьте запуск на общей ветке, затем повторите проверку PR.")
    print(f"CI / integration: подтверждён запуск {run_id}")
