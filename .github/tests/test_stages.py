import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
POLICY = ROOT / ".github/scripts/policy.py"
REPO = "example/analytics"


class Stages(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.env = {
            "PATH": os.defpath, "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_AUTHOR_NAME": "fixture", "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
            "GIT_COMMITTER_NAME": "fixture", "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
            "GITHUB_REPOSITORY": REPO,
        }
        self.git("init", "--template=", "-b", "main")
        self.change("docs/guide.md")
        self.change("backend/macos/main.c")
        self.base = self.commit("base")
        self.git("checkout", "-b", "topic")

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.root, env=self.env, check=True, timeout=10,
            capture_output=True, text=True,
        ).stdout.strip()

    def change(self, name):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("fixture\n")

    def commit(self, msg):
        self.git("add", "--all")
        self.git("commit", "-m", msg)
        return self.git("rev-parse", "HEAD")

    def merge(self, target="integration", *, advance=False):
        head = self.commit("topic")
        self.git("checkout", "main")
        if advance:
            self.change("other.rs")
            self.base = self.commit("later")
        self.git("merge", "--no-ff", "topic", "-m", "test merge")
        return {
            "GITHUB_EVENT_NAME": "pull_request", "GITHUB_REF": "refs/pull/1/merge",
            "GITHUB_SHA": self.git("rev-parse", "HEAD"), "GITHUB_BASE_REF": target,
            "GITHUB_HEAD_REF": "integration" if target == "main" else "dev/topic",
            "PR_HEAD_REPOSITORY": REPO, "PR_BASE_REPOSITORY": REPO,
            "PR_HEAD_SHA": head, "PR_BASE_SHA": self.base,
        }

    def plan(self, event, stage, *, macos=False, scan=False):
        result = subprocess.run(
            [sys.executable, "-IB", POLICY, "plan"], cwd=self.root, env=self.env | event,
            capture_output=True, text=True, timeout=10, check=False,
        )
        if stage is None:
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, "")
            return
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"stage={stage}\n", result.stdout)
        self.assertIn(f"macos={str(macos).lower()}\n", result.stdout)
        self.assertIn(f"scan={str(scan).lower()}\n", result.stdout)

    def test_docs_only(self):
        self.change("docs/usage.md")
        self.plan(self.merge(), "docs")

    def test_docs_links_must_resolve_inside_the_snapshot(self):
        (self.root / "docs/guide.md").write_text("# Быстрый старт\n")
        (self.root / "README.md").write_text("[Можно](docs/guide.md#быстрый-старт)\n")
        self.plan(self.merge(), "docs")

    def test_missing_anchor_rejected(self):
        (self.root / "README.md").write_text("[Раздел](docs/guide.md#нет-раздела)\n")
        self.plan(self.merge(), None)

    def test_stale_link_after_deletion_rejected(self):
        self.git("rm", "docs/guide.md")
        (self.root / "README.md").write_text("[Раздел](docs/guide.md)\n")
        self.plan(self.merge(), None)

    def test_docs_symlink_rejected(self):
        (self.root / "docs/alias.md").symlink_to("guide.md")
        self.plan(self.merge(), None)

    def test_parallel_dev_change_does_not_require_refresh(self):
        self.change("frontend/src/overview.tsx")
        self.plan(self.merge(advance=True), "fast")

    def test_browser_login_entry_is_not_an_ordinary_ui_change(self):
        self.change("frontend/src/main.tsx")
        self.plan(self.merge(), "browser")

    def test_test_provider_is_a_live_browser_input(self):
        self.change("frontend/tests/provider.mjs")
        self.plan(self.merge(), "browser")

    def test_native_authorization_and_migration_entry(self):
        self.change("backend/src/cli.rs")
        self.plan(self.merge(), "browser", macos=True)

    def test_independent_green_changes_can_break_combined_branch(self):
        # Один PR добавляет ссылку, другой удаляет её цель. Git объединяет их без конфликта.
        (self.root / "README.md").write_text("[Документ](docs/guide.md)\n")
        linked = self.merge()
        self.plan(linked, "docs")
        self.git("checkout", "-b", "remove", self.base)
        self.git("rm", "docs/guide.md")
        removed = self.commit("remove guide")
        self.git("checkout", "-b", "integration", self.base)
        self.git("merge", "--no-ff", "remove", "-m", "test remove")
        self.plan(linked | {"PR_HEAD_SHA": removed, "GITHUB_SHA": self.git("rev-parse", "HEAD")}, "docs")
        self.git("merge", "--no-ff", "topic", "-m", "integrate both")
        self.plan({"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/integration",
                   "PUSH_DELETED": "false", "GITHUB_SHA": self.git("rev-parse", "HEAD")}, None)

    def test_rename_cannot_disguise_a_native_deletion_as_docs(self):
        self.git("mv", "backend/macos/main.c", "docs/example.md")
        self.plan(self.merge(), "fast", macos=True)

    def test_installation_guide_is_in_package(self):
        self.change("docs/installation.md")
        self.plan(self.merge(), "fast", macos=True)

    def test_license_collection_checks_every_binary(self):
        self.change("scripts/rust-notices.sh")
        self.plan(self.merge(), "delivery", macos=True)

    def test_desktop_window_runs_native_checks(self):
        self.change("desktop/Window.swift")
        self.plan(self.merge(), "fast", macos=True)

    def test_cli_docs_are_a_shipped_input(self):
        self.change("docs/cli.md")
        self.plan(self.merge(), "delivery", macos=True)

    def test_release_workflow_checks_every_platform_and_scans(self):
        self.change(".github/workflows/release.yml")
        self.plan(self.merge(), "delivery", macos=True, scan=True)

    def test_release_tools_keep_browser_checks_on_mixed_change(self):
        self.change("scripts/distribution.py")
        self.change("backend/src/access.rs")
        self.plan(self.merge(), "delivery", macos=True)

    def test_ci_auth_and_migration_changes_combine(self):
        self.change(".github/workflows/check.yml")
        self.change("backend/src/access.rs")
        self.change("backend/src/migration.rs")
        self.plan(self.merge(), "browser", scan=True)

    def test_pushes(self):
        event = {"GITHUB_EVENT_NAME": "push", "GITHUB_SHA": self.base, "PUSH_DELETED": "false"}
        self.plan(event | {"GITHUB_REF": "refs/heads/integration"}, "integration")
        self.plan(event | {"GITHUB_REF": "refs/heads/dev/test"}, None)
        self.plan(event | {"GITHUB_REF": "refs/heads/integration", "PUSH_DELETED": "true"}, None)

    def test_candidate_cannot_be_downgraded_by_docs_or_fake_sha(self):
        self.change("README.md")
        event = self.merge("main")
        self.plan(event, "candidate", macos=True)
        for field in ["PR_BASE_SHA", "PR_HEAD_SHA", "GITHUB_SHA"]:
            with self.subTest(field=field):
                self.plan(event | {field: "f" * len(self.base)}, None)
        self.plan(event | {"PR_HEAD_REPOSITORY": "fork/analytics"}, None)
        push = {"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/main", "PUSH_DELETED": "false"}
        self.plan(push | {"GITHUB_SHA": event["GITHUB_SHA"]}, "main")
        self.plan(push | {"GITHUB_SHA": self.base}, None)

    def test_outdated_candidate_rejected_before_and_after_merge(self):
        self.change("README.md")
        event = self.merge("main", advance=True)
        self.plan(event, None)
        self.plan({"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/main",
                   "PUSH_DELETED": "false", "GITHUB_SHA": event["GITHUB_SHA"]}, None)

    def test_conflict_markers_are_not_an_allowed_fast_path(self):
        (self.root / "README.md").write_text("<<<<<<< incomplete\n")
        self.plan(self.merge(), None)
