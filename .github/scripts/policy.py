import json
import os
import pathlib
import re
import subprocess
import sys
import tomllib


def check_pull_request(event, repository):
    try:
        pr = event["pull_request"]
        head, base = pr["head"], pr["base"]
        same_repo = head["repo"]["full_name"] == base["repo"]["full_name"] == repository
        source, target = head["ref"], base["ref"]
        allowed = isinstance(source, str) and (
            (target == "integration" and source.startswith("dev/") and len(source) > 4)
            or (source == "integration" and target == "main")
        )
        if same_repo and allowed:
            return
    except (KeyError, TypeError):
        pass
    raise ValueError("PR_ROUTE: разрешены только dev/* → integration и integration → main из этого репозитория")


def check_release(tag, revision, backend_version, frontend_version, cwd, env=None):
    if not re.fullmatch(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", tag):
        raise ValueError("RELEASE_VERSION: нужен стабильный тег vMAJOR.MINOR.PATCH")
    if tag != f"v{backend_version}" or backend_version != frontend_version:
        raise ValueError("RELEASE_VERSION: тег и версии Rust/React должны совпадать")
    resolved = subprocess.run(
        ["git", "rev-parse", "--verify", f"refs/tags/{tag}^{{commit}}"],
        cwd=cwd, env=env, capture_output=True, text=True, timeout=15, check=False,
    )
    if resolved.returncode or resolved.stdout.strip() != revision:
        raise ValueError("RELEASE_REF: тег не совпадает с ревизией события")
    accepted = subprocess.run(
        ["git", "merge-base", "--is-ancestor", revision, "refs/remotes/origin/main"],
        cwd=cwd, env=env, capture_output=True, timeout=15, check=False,
    )
    if accepted.returncode:
        raise ValueError("RELEASE_MAIN: ревизия не подтверждена в origin/main")


def main():
    event = json.loads(pathlib.Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    name = os.environ["GITHUB_EVENT_NAME"]
    ref = os.environ["GITHUB_REF"]
    if name == "pull_request":
        check_pull_request(event, os.environ["GITHUB_REPOSITORY"])
    elif name == "push" and not event.get("deleted", False):
        if ref.startswith("refs/tags/"):
            backend = tomllib.loads(pathlib.Path("backend/Cargo.toml").read_text())
            frontend = json.loads(pathlib.Path("frontend/package.json").read_text())
            check_release(
                ref.removeprefix("refs/tags/"), os.environ["GITHUB_SHA"],
                backend["package"]["version"], frontend["version"], pathlib.Path.cwd(),
            )
        elif not (ref in {"refs/heads/main", "refs/heads/integration"} or ref.startswith("refs/heads/dev/")):
            raise ValueError("CI_EVENT: неизвестная ветка")
    else:
        raise ValueError("CI_EVENT: неподдерживаемое событие")
    print("CI policy: OK")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError) as error:
        # Не печатаем исходное событие, пути и вывод дочерних процессов.
        message = "CI_POLICY: не удалось проверить входные данные"
        if isinstance(error, ValueError) and str(error).startswith(("PR_ROUTE:", "RELEASE_", "CI_EVENT:")):
            message = str(error)
        sys.exit(message)
