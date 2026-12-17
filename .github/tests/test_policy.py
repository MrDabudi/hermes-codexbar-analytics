import importlib.util
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("policy", ROOT / ".github/scripts/policy.py")
assert spec is not None and spec.loader is not None
policy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(policy)
REPO = "example/analytics"


def pull(head, base, head_repo=REPO):
    return {
        "pull_request": {
            "head": {"ref": head, "repo": {"full_name": head_repo}},
            "base": {"ref": base, "repo": {"full_name": REPO}},
        }
    }


class Routes(unittest.TestCase):
    def test_allowed_routes(self):
        for head, base in [("dev/topic", "integration"), ("integration", "main")]:
            with self.subTest(head=head, base=base):
                policy.check_pull_request(pull(head, base), REPO)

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
                policy.check_pull_request(pull(head, base, repo), REPO)

    def test_incomplete_event_rejected(self):
        for event in [{}, {"pull_request": None}, {"pull_request": {"head": {}}}]:
            with self.subTest(event=event), self.assertRaises(ValueError):
                policy.check_pull_request(event, REPO)


if __name__ == "__main__":
    unittest.main()
