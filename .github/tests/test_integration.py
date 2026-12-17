import importlib.util
import pathlib
import unittest
from unittest.mock import patch

ROOT = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("integration", ROOT / ".github/scripts/integration.py")
assert spec is not None and spec.loader is not None
integration = importlib.util.module_from_spec(spec)
spec.loader.exec_module(integration)

REPO = "example/analytics"
SHA = "a" * 64


class Integration(unittest.TestCase):
    def setUp(self):
        self.run_data = {
            "id": 71, "run_attempt": 2, "path": ".github/workflows/ci.yml", "event": "push",
            "head_branch": "integration", "head_sha": SHA, "status": "completed", "conclusion": "success",
            "head_repository": {"full_name": REPO}, "repository": {"full_name": REPO},
        }
        self.job = {
            "name": "CI / integration", "run_id": 71, "run_attempt": 2, "head_sha": SHA,
            "head_branch": "integration", "status": "completed", "conclusion": "success",
        }
        self.tip = {"sha": SHA}
        self.runs = {"total_count": 1, "workflow_runs": [self.run_data]}
        self.jobs = {"total_count": 1, "jobs": [self.job]}
        self.responses = {
            "git/ref/heads/integration": {"object": self.tip},
            f"actions/runs?branch=integration&event=push&head_sha={SHA}&per_page=100": self.runs,
            "actions/runs/71/jobs?per_page=100": self.jobs,
        }

    def verify(self):
        integration.require_green(REPO, SHA, self.responses.__getitem__)

    def test_only_exact_green_push_is_accepted(self):
        self.verify()
        for obj in (self.run_data, self.job):
            for field, value in [
                ("status", "queued"), ("status", "in_progress"), ("conclusion", None),
                ("conclusion", "cancelled"), ("conclusion", "failure"), ("conclusion", "skipped"),
                ("head_sha", "b" * 64), ("head_branch", "dev/green"),
            ]:
                with self.subTest(field=field, value=value), patch.dict(obj, {field: value}), self.assertRaises(ValueError):
                    self.verify()

    def test_other_sources_are_not_evidence(self):
        self.verify()
        for obj, field, value in [
            (self.run_data, "event", "pull_request"), (self.run_data, "path", ".github/workflows/other.yml"),
            (self.run_data, "head_repository", {"full_name": "other/analytics"}),
            (self.run_data, "repository", {"full_name": "other/analytics"}),
            (self.job, "name", "CI / fast"), (self.job, "run_attempt", 1), (self.job, "run_id", 70),
            (self.tip, "sha", "b" * 64),
        ]:
            with self.subTest(field=field), patch.dict(obj, {field: value}), self.assertRaises(ValueError):
                self.verify()

    def test_missing_ambiguous_or_incomplete_read_fails_closed(self):
        self.verify()
        for response, key, item in [(self.runs, "workflow_runs", self.run_data), (self.jobs, "jobs", self.job)]:
            for rows, count in [([], 0), ([item, item], 2), ([item], 2)]:
                with (
                    self.subTest(key=key, count=count),
                    patch.dict(response, {key: rows, "total_count": count}),
                    self.assertRaises(ValueError),
                ):
                    self.verify()
