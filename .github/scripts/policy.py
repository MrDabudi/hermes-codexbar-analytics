import json
import os
import pathlib
import posixpath
import re
import subprocess
import sys
import tomllib
import urllib.parse


def check_pull_request(env):
    repository = env.get("GITHUB_REPOSITORY")
    source, target = env.get("GITHUB_HEAD_REF"), env.get("GITHUB_BASE_REF")
    same_repo = env.get("PR_HEAD_REPOSITORY") == env.get("PR_BASE_REPOSITORY") == repository
    allowed = isinstance(source, str) and (
        (target == "integration" and source.startswith("dev/") and len(source) > 4)
        or (source == "integration" and target == "main")
    )
    if not (repository and same_repo and allowed):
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


def git(*args):
    return subprocess.run(
        ["git", *args], check=True, capture_output=True, timeout=30,
    ).stdout


def check_links():
    # Только объекты Git: ссылки в Markdown не открывают файлы вне снимка и не выходят в сеть.
    tree = {}
    for entry in git("ls-tree", "-r", "-t", "-z", "HEAD").split(b"\0"):
        if entry:
            meta, name = entry.split(b"\t", 1)
            mode, _, oid = meta.split()
            tree[os.fsdecode(name)] = (mode, oid.decode())
    docs = {}
    for path, (mode, oid) in tree.items():
        if path.endswith(".md"):
            if mode != b"100644":
                raise ValueError("CI_EVENT: ожидался обычный файл Markdown")
            docs[path] = git("cat-file", "blob", oid).decode()
    for path, text in docs.items():
        for link in re.findall(r"\[[^\]]*\]\(([^\s)]+)\)", text):
            if link.startswith(("http://", "https://", "mailto:")):
                continue
            dest, _, anchor = link.partition("#")
            target = posixpath.normpath(posixpath.join(posixpath.dirname(path), urllib.parse.unquote(dest)))
            target = target if dest else path
            if target not in tree:
                raise ValueError(f"CI_EVENT: {path!r}: нет цели относительной ссылки {link!r}")
            if anchor and target in docs:
                headings = re.findall(r"^#{1,6}\s+(.+)$", docs[target], re.MULTILINE)
                slugs = {re.sub(r"[^\w\s-]", "", title.lower()).replace(" ", "-") for title in headings}
                if urllib.parse.unquote(anchor) not in slugs:
                    raise ValueError(f"CI_EVENT: {path!r}: нет раздела {link!r}")


def plan(env):
    # На PR checkout — пробное слияние. Ревизии события только сравниваем, не передаём их в git.
    revision, *parents = git("show", "-s", "--format=%H %P", "HEAD").decode().split()
    if revision != env["GITHUB_SHA"]:
        raise ValueError("CI_EVENT: неверный checkout")
    check_links()
    if env["GITHUB_EVENT_NAME"] == "push":
        if env["GITHUB_REF"] == "refs/heads/integration":
            return "integration", False, False
        if env["GITHUB_REF"] != "refs/heads/main" or len(parents) != 2:
            raise ValueError("CI_EVENT: ожидалось слияние в main")
        stage = "main"
    else:
        if parents != [env["PR_BASE_SHA"], env["PR_HEAD_SHA"]]:
            raise ValueError("CI_EVENT: родители пробного слияния не совпадают с PR")
        git("diff", "--check", "HEAD^1...HEAD^2", "--")
        if env["GITHUB_BASE_REF"] == "integration":
            # Не теряем исходный путь при переименовании и не ограничиваемся первой страницей API.
            names = git("diff", "--name-only", "--no-renames", "-z", "HEAD^1...HEAD^2", "--")
            paths = {os.fsdecode(p) for p in names.split(b"\0") if p}
            return dev_plan(paths)
        stage = "candidate"

    # Строгое основание только для main. Выпуск проверяет исходный SHA integration, не иной merge-tree.
    git("merge-base", "--is-ancestor", "HEAD^1", "HEAD^2")
    if git("rev-parse", "HEAD^{tree}") != git("rev-parse", "HEAD^2^{tree}"):
        raise ValueError("CI_EVENT: дерево main отличается от кандидата")
    return stage, stage == "candidate", False


def dev_plan(paths):
    scan = any(p.startswith(".github/") for p in paths)
    if paths & {
        "scripts/distribution.py", "scripts/build-linux.sh", "scripts/report.sh", "docs/cli.md",
        "scripts/rust-notices.sh", "frontend/vite.config.ts",
        "tests/test_distribution.py", "tests/cli_archive.py", "docker/Dockerfile",
        "docker/Dockerfile.dockerignore", "docker/report.sh", "tests/docker_report.py",
        ".github/workflows/build.yml", ".github/workflows/release.yml",
    }:
        return "delivery", True, scan
    # В cli.rs есть платформозависимые запуск confirm-owner и вход в перенос истории.
    native = any(p.startswith(("backend/macos/", "desktop/")) for p in paths) or bool(paths & {
        "scripts/build-desktop.sh", "scripts/icon.swift", "tests/desktop.py", "tests/dmg.py",
        "tests/DesktopPolicy.swift", "tests/ServiceChecks.swift", "tests/WindowChecks.swift",
        "backend/src/cli.rs",
        "scripts/build-macos.sh", "scripts/package-macos.sh", "scripts/manage.command",
        "docker/build-macos.sh", "docs/installation.md", "frontend/THIRD_PARTY.md", "LICENSE",
        "tests/package.py", "tests/usage.py", "tests/fixtures/usage.json",
    })
    if not native and paths and all(
        p in {"README.md", "CHANGELOG.md", "docker/README.md"}
        or (p.startswith("docs/") and p.endswith(".md")) for p in paths
    ):
        return "docs", False, False
    browser = bool(paths & {
        "backend/src/access.rs", "backend/src/server.rs", "backend/src/migration.rs", "backend/src/cli.rs",
        "frontend/src/access.ts", "frontend/src/main.tsx", "frontend/src/settings.tsx",
        "frontend/tests/browser.mjs", "frontend/tests/live.mjs", "frontend/tests/provider.mjs",
        "frontend/codexbar/hermes-analytics.js",
    })
    return "browser" if browser else "fast", native, scan


def main():
    name = os.environ["GITHUB_EVENT_NAME"]
    if name == "pull_request":
        check_pull_request(os.environ)
    elif name == "push" and os.environ.get("PUSH_DELETED") == "false":
        ref = os.environ["GITHUB_REF"]
        if ref.startswith("refs/tags/"):
            backend = tomllib.loads(pathlib.Path("backend/Cargo.toml").read_text())
            frontend = json.loads(pathlib.Path("frontend/package.json").read_text())
            check_release(
                ref.removeprefix("refs/tags/"), os.environ["GITHUB_SHA"],
                backend["package"]["version"], frontend["version"], pathlib.Path.cwd(),
            )
        elif ref not in {"refs/heads/main", "refs/heads/integration"}:
            raise ValueError("CI_EVENT: неизвестная ветка")
    else:
        raise ValueError("CI_EVENT: неподдерживаемое событие")
    if sys.argv[1:] == ["plan"]:
        stage, macos, scan = plan(os.environ)
        print(f"stage={stage}\nmacos={str(macos).lower()}\nscan={str(scan).lower()}")
    elif not sys.argv[1:]:
        print("CI policy: OK")
    else:
        raise ValueError("CI_EVENT: неизвестный режим")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError) as error:
        # Не печатаем исходное событие, пути и вывод дочерних процессов.
        message = "CI_POLICY: не удалось проверить входные данные"
        if isinstance(error, ValueError) and str(error).startswith(("PR_ROUTE:", "RELEASE_", "CI_EVENT:")):
            message = str(error)
        sys.exit(message)
