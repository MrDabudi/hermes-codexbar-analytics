"""Проверять именно push текущей integration, а не PR со схожим именем задания."""

import json
import os
import re
import subprocess
import sys


def single(response, key, field, value):
    rows = response[key]
    if len(rows) != response["total_count"]:
        raise ValueError("incomplete")
    match, = (row for row in rows if row[field] == value)
    return match


def require_green(repository, sha, get):
    if not re.fullmatch(r"[0-9a-f]{40}(?:[0-9a-f]{24})?", sha):
        raise ValueError("revision")
    runs = get(f"actions/runs?branch=integration&event=push&head_sha={sha}&per_page=100")
    run = single(runs, "workflow_runs", "path", ".github/workflows/ci.yml")
    if (run["event"] != "push" or run["repository"]["full_name"] != repository
            or run["head_repository"]["full_name"] != repository or type(run["id"]) is not int):
        raise ValueError("source")
    jobs = get(f"actions/runs/{run['id']}/jobs?per_page=100")
    gate = single(jobs, "jobs", "name", "CI / integration")
    for item in (run, gate):
        if (item["head_branch"] != "integration" or item["head_sha"] != sha
                or item["status"] != "completed" or item["conclusion"] != "success"):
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
    try:
        run_id = require_green(os.environ["GITHUB_REPOSITORY"], os.environ["PR_HEAD_SHA"], get)
    except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError):
        sys.exit("Нет подтверждённого успешного push CI / integration для текущего SHA. "
                 "Проверьте запуск на общей ветке, затем повторите проверку PR.")
    print(f"CI / integration: подтверждён запуск {run_id}")
