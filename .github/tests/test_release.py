import importlib.util
import os
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("policy", ROOT / ".github/scripts/policy.py")
assert spec is not None and spec.loader is not None
policy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(policy)


class Release(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update({
            "GIT_AUTHOR_NAME": "fixture", "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
            "GIT_COMMITTER_NAME": "fixture", "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
        })
        self.git("-c", "init.templateDir=", "init", "-b", "main")
        self.git("commit", "--allow-empty", "-m", "accepted")
        self.head = self.git("rev-parse", "HEAD")
        self.git("update-ref", "refs/remotes/origin/main", self.head)
        self.git("tag", "v2.0.0")

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.root, env=self.env, check=True,
            capture_output=True, text=True,
        ).stdout.strip()

    def check(self, tag="v2.0.0", sha=None, backend="2.0.0", frontend="2.0.0"):
        policy.check_release(tag, sha or self.head, backend, frontend, self.root, self.env)

    def test_accepted_main_tag(self):
        self.check()

    def test_annotated_tag_and_accepted_ancestor(self):
        self.git("tag", "-d", "v2.0.0")
        self.git("tag", "-a", "v2.0.0", "-m", "release")
        self.git("commit", "--allow-empty", "-m", "next main")
        self.git("update-ref", "refs/remotes/origin/main", self.git("rev-parse", "HEAD"))
        self.check()

    def test_tag_outside_main_rejected(self):
        self.git("commit", "--allow-empty", "-m", "not accepted")
        other = self.git("rev-parse", "HEAD")
        self.git("tag", "v2.0.1", other)
        with self.assertRaisesRegex(ValueError, "RELEASE_MAIN"):
            self.check("v2.0.1", other, "2.0.1", "2.0.1")

    def test_tag_cannot_move_from_event_revision(self):
        self.git("commit", "--allow-empty", "-m", "moved")
        self.git("tag", "-f", "v2.0.0")
        with self.assertRaisesRegex(ValueError, "RELEASE_REF"):
            self.check()

    def test_versions_and_tag_format(self):
        for tag, backend, frontend in [
            ("v02.0.0", "02.0.0", "02.0.0"),
            ("v2.0.0-rc.1", "2.0.0", "2.0.0"),
            ("v2.0.0;echo bad", "2.0.0", "2.0.0"),
            ("v2.0.0", "2.0.1", "2.0.0"),
            ("v2.0.0", "2.0.0", "2.0.1"),
        ]:
            with self.subTest(tag=tag, backend=backend, frontend=frontend), self.assertRaisesRegex(ValueError, "RELEASE_VERSION"):
                self.check(tag, backend=backend, frontend=frontend)

    def test_missing_main_fails_closed(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        with self.assertRaisesRegex(ValueError, "RELEASE_MAIN"):
            self.check()


if __name__ == "__main__":
    unittest.main()
