"""Проверяем суммарные требования к ветке: правила GitHub накладываются друг на друга."""

import json
import pathlib
import unittest

SETTINGS = pathlib.Path(__file__).resolve().parents[1] / "settings"


class BranchRules(unittest.TestCase):
    def checks(self, branch):
        rules = []
        for path in SETTINGS.glob("*.json"):
            spec = json.loads(path.read_bytes())
            if spec.get("target") != "branch":
                continue
            refs = spec["conditions"]["ref_name"]
            if f"refs/heads/{branch}" not in refs["include"]:
                continue
            self.assertEqual(refs["exclude"], [])
            self.assertEqual(spec["enforcement"], "active")
            self.assertEqual(spec["bypass_actors"], [])
            rules.extend(spec["rules"])
        types = {rule["type"] for rule in rules}
        self.assertTrue({"pull_request", "deletion", "non_fast_forward"} <= types)
        self.assertEqual("code_scanning" in types, branch == "main")
        checks = []
        for rule in rules:
            if rule["type"] == "pull_request":
                params = rule["parameters"]
                self.assertEqual(params["required_approving_review_count"], 1)
                self.assertIs(params["require_code_owner_review"], True)
                self.assertIs(params["dismiss_stale_reviews_on_push"], True)
                self.assertIs(params["required_review_thread_resolution"], True)
                # Владелец мог сам влить предыдущий PR в integration.
                self.assertIs(params["require_last_push_approval"], False)
            if rule["type"] == "required_status_checks":
                params = rule["parameters"]
                self.assertIs(params["strict_required_status_checks_policy"], branch == "main")
                self.assertIs(params["do_not_enforce_on_create"], False)
                for check in params["required_status_checks"]:
                    self.assertEqual(check["integration_id"], 15368)
                    checks.append(check["context"])
        return checks

    def test_integration_accepts_fast_without_strict_or_scanning(self):
        self.assertEqual(self.checks("integration"), ["CI / fast"])

    def test_edit_produces_the_same_required_jobs_as_synchronize(self):
        # GitHub рассматривает последнюю группу проверок workflow на этой ревизии.
        # Пропуск всего запуска после редактуры оставляет статус в ожидании.
        for name in ("ci.yml", "codeql.yml"):
            with self.subTest(workflow=name):
                workflow = (SETTINGS.parent / "workflows" / name).read_text()
                self.assertRegex(workflow, r"(?m)^\s+types:.*\bedited\b")
                self.assertNotRegex(workflow, r"github\.event\.(?:action\b|changes\.base\b)")

    def test_main_requires_green_push_even_after_pr_was_green(self):
        languages = ("actions", "c-cpp", "javascript-typescript", "python", "rust", "swift")
        self.assertCountEqual(self.checks("main"), [
            "CI / integration", "CI", *(f"CodeQL ({language})" for language in languages),
        ])
