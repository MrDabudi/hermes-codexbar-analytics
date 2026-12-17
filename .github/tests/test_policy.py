import importlib.util
import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("policy", ROOT / ".github/scripts/policy.py")
assert spec is not None and spec.loader is not None
policy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(policy)
REPO = "example/analytics"


def pull(head, base, head_repo=REPO):
    return {
        "GITHUB_EVENT_NAME": "pull_request", "GITHUB_REF": "refs/pull/1/merge",
        "GITHUB_REPOSITORY": REPO, "GITHUB_HEAD_REF": head, "GITHUB_BASE_REF": base,
        "PR_HEAD_REPOSITORY": head_repo, "PR_BASE_REPOSITORY": REPO,
    }


def run_policy(**env):
    return subprocess.run(
        [sys.executable, "-IB", ".github/scripts/policy.py"], cwd=ROOT, env=env,
        stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=10, check=False,
    )


class EventInput(unittest.TestCase):
    def test_only_route_metadata_controls_pr(self):
        env = pull("dev/topic", "integration")
        with self.subTest(case="no event file"):
            allowed = run_policy(**env)
            self.assertEqual((allowed.returncode, allowed.stdout, allowed.stderr), (0, "CI policy: OK\n", ""))
        with tempfile.TemporaryDirectory() as tmp:
            event = pathlib.Path(tmp) / "unrelated.json"
            event.write_text(json.dumps({"pull_request": {
                "head": {"ref": "dev/topic", "repo": {"full_name": REPO}},
                "base": {"ref": "integration", "repo": {"full_name": REPO}},
            }}))
            env.update(GITHUB_EVENT_PATH=str(event), PR_HEAD_REPOSITORY="fork/analytics")
            rejected = run_policy(**env)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertEqual(rejected.stdout, "")
        self.assertTrue(rejected.stderr.startswith("PR_ROUTE:"))
        self.assertNotIn(str(event), rejected.stderr)

    def test_push_requires_explicit_non_deletion(self):
        env = {"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/integration"}
        allowed = run_policy(**env, PUSH_DELETED="false")
        self.assertEqual((allowed.returncode, allowed.stdout), (0, "CI policy: OK\n"))
        for flag in [None, "true", "null", "", "0", '"false"']:
            with self.subTest(flag=flag):
                rejected = run_policy(**env) if flag is None else run_policy(**env, PUSH_DELETED=flag)
                self.assertNotEqual(rejected.returncode, 0)
                self.assertTrue(rejected.stderr.startswith("CI_EVENT:"))
                self.assertEqual(rejected.stdout, "")


class Routes(unittest.TestCase):
    def test_allowed_routes(self):
        for head, base in [("dev/topic", "integration"), ("integration", "main")]:
            with self.subTest(head=head, base=base):
                policy.check_pull_request(pull(head, base))

    def test_rejected_routes_and_forks(self):
        for head, base, repo in [
            ("dev/topic", "main", REPO),
            ("main", "integration", REPO),
            ("dev/", "integration", REPO),
            ("feature/topic", "integration", REPO),
            ("integration", "dev/topic", REPO),
            ("dev/topic", "integration", "fork/analytics"),
            ("integration", "main", "fork/analytics"),
        ]:
            with self.subTest(head=head, base=base, repo=repo), self.assertRaisesRegex(ValueError, "PR_ROUTE"):
                policy.check_pull_request(pull(head, base, repo))

    def test_incomplete_event_rejected(self):
        valid = pull("dev/topic", "integration")
        for field in [
            "GITHUB_HEAD_REF", "GITHUB_BASE_REF", "GITHUB_REPOSITORY",
            "PR_HEAD_REPOSITORY", "PR_BASE_REPOSITORY",
        ]:
            incomplete = valid.copy()
            del incomplete[field]
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "PR_ROUTE"):
                policy.check_pull_request(incomplete)
        with self.assertRaisesRegex(ValueError, "PR_ROUTE"):
            policy.check_pull_request({"GITHUB_HEAD_REF": "dev/topic", "GITHUB_BASE_REF": "integration"})


if __name__ == "__main__":
    unittest.main()
