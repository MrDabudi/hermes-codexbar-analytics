import importlib.util
import json
import os
import pathlib
import runpy
import subprocess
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
        self.run_data: dict[str, object] = {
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

    def test_only_the_pre_build_check_waits(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        route, gate = workflow.split("\n  gate:\n")
        command = "run: python3 -IB .github/scripts/integration.py"
        self.assertIn(command + " --wait\n", route)
        self.assertIn(command + "\n", gate)
        self.assertNotIn("--wait", gate)

    def test_waits_for_matching_push_even_before_its_gate_exists(self):
        states = iter([None, "queued", "in_progress", "completed"])

        def gh(command, **kwargs):
            endpoint = command[-1].removeprefix(f"repos/{REPO}/")
            response = self.responses[endpoint]
            if response is self.runs:
                status = next(states)
                if status is None:
                    response = {"total_count": 0, "workflow_runs": []}
                else:
                    self.run_data.update(status=status, conclusion="success" if status == "completed" else None)
            if response is self.jobs:
                self.assertEqual(self.run_data["status"], "completed", "gate not yet available")
            return subprocess.CompletedProcess(command, 0, stdout=json.dumps(response).encode())

        with (
            patch.dict(os.environ, {"GITHUB_REPOSITORY": REPO, "PR_HEAD_SHA": SHA}, clear=True),
            patch("sys.argv", ["integration.py", "--wait"]),
            patch("subprocess.run", side_effect=gh),
            patch("time.sleep") as sleep,
        ):
            runpy.run_path(str(ROOT / ".github/scripts/integration.py"), run_name="__main__")
        self.assertEqual(sleep.call_count, 3)

    def test_pending_push_cannot_extend_the_deadline(self):
        self.run_data.update(status="in_progress", conclusion=None)

        def late_success(_seconds):
            self.run_data.update(status="completed", conclusion="success")

        with (
            patch("time.monotonic", side_effect=[0, 599, 600]),
            patch("time.sleep", side_effect=late_success) as sleep,
            self.assertRaises(TimeoutError),
        ):
            integration.require_green(REPO, SHA, self.responses.__getitem__, wait=True)
        sleep.assert_called_once_with(1)

    def test_wait_does_not_follow_a_replacement_or_accept_a_failed_push(self):
        for field, value in [("id", 72), ("run_attempt", 3), ("head_sha", "b" * 64),
                             ("conclusion", "failure"), ("conclusion", "cancelled")]:
            with self.subTest(field=field, value=value), patch.dict(self.run_data), patch.dict(self.job):
                self.run_data.update(status="in_progress", conclusion=None)

                def finish(_seconds):
                    self.run_data.update(status="completed", conclusion="success")
                    self.run_data[field] = value
                    self.job["run_id" if field == "id" else field] = value

                with patch("time.sleep", side_effect=finish) as sleep, self.assertRaises(ValueError):
                    integration.require_green(REPO, SHA, self.responses.__getitem__, wait=True)
                sleep.assert_called_once()

    def test_disappearing_run_is_not_an_initial_empty_response(self):
        self.run_data.update(status="queued", conclusion=None)

        def disappear(_seconds):
            self.runs.update(total_count=0, workflow_runs=[])

        with patch("time.sleep", side_effect=disappear) as sleep, self.assertRaises(ValueError):
            integration.require_green(REPO, SHA, self.responses.__getitem__, wait=True)
        sleep.assert_called_once()

    def test_no_wait_at_final_gate_or_on_invalid_evidence(self):
        self.run_data.update(status="in_progress", conclusion=None)
        with patch("time.sleep", side_effect=AssertionError("unexpected wait")):
            with self.assertRaises(ValueError):
                self.verify()
            for obj, change in [(self.tip, {"sha": "b" * 64}), (self.run_data, {"event": "pull_request"}),
                                (self.runs, {"total_count": 2}), (self.run_data, {"status": "completed"})]:
                with self.subTest(change=change), patch.dict(obj, change), self.assertRaises(ValueError):
                    integration.require_green(REPO, SHA, self.responses.__getitem__, wait=True)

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
