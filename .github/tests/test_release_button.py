"""Проверяем реальные шаги кнопки на закрытом наборе ответов gh, без сети и ключей."""

import base64
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import textwrap
import unittest

WORKFLOW = pathlib.Path(__file__).resolve().parents[1] / "workflows/start-release.yml"
REPO = "MrDabudi/hermes-codexbar-analytics"
SHA = "c" * 64
TAG = "v2.0.1"


class ReleaseButton(unittest.TestCase):
    def test_only_explicit_owner_dispatch_can_reach_the_secret(self):
        self.assertTrue(WORKFLOW.is_file(), "Нет ручной кнопки выпуска в Actions")
        source = WORKFLOW.read_text()
        self.assertIn("\non:\n  workflow_dispatch:", source)
        self.assertIn("type: boolean\n        default: false", source)
        check, tag = source.split("\n  tag:\n")
        self.assertNotIn("secrets.", check)
        self.assertNotIn("uses:", source)
        self.assertNotIn("write", source.split("jobs:")[0])
        for required in ("needs: check", "inputs.publish", "github.actor == github.repository_owner",
                         "github.triggering_actor == github.repository_owner", "github.ref == 'refs/heads/main'",
                         "github.ref_protected", "environment: release-tag", "- *verify"):
            self.assertIn(required, tag)
        self.assertEqual(source.count("secrets.RELEASE_TAG_TOKEN"), 1)
        self.assertNotIn("${{ inputs.", source.partition("run: |\n")[2])

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.env = {
            "HOME": tmp.name, "PATH": tmp.name, "GITHUB_REPOSITORY": REPO,
            "GITHUB_ACTOR": "MrDabudi", "GITHUB_TRIGGERING_ACTOR": "MrDabudi",
            "GITHUB_REPOSITORY_OWNER": "MrDabudi", "GITHUB_EVENT_NAME": "workflow_dispatch",
            "GITHUB_RUN_ATTEMPT": "1", "GITHUB_REF": "refs/heads/main", "GITHUB_REF_PROTECTED": "true",
            "GITHUB_SHA": SHA, "VERSION": "2.0.1", "GITHUB_STEP_SUMMARY": str(self.root / "summary"),
        }
        self.db = self.fixture()
        # В PATH нет системного gh; подмена принимает только ожидаемые команды и пишет только в tmp.
        gh = self.root / "gh"
        gh.write_text(f"#!{sys.executable} -IB\n" + textwrap.dedent('''
            import json, pathlib, sys
            p = pathlib.Path
            args = sys.argv[1:]
            assert args[:3] == ["api", "--hostname", "github.com"]
            with p("calls").open("a") as f:
                print(json.dumps(args[3:]), file=f)
            db = json.loads(p("replies").read_bytes())
            if args[3:5] == ["--method", "POST"]:
                if db.get("post_error"):
                    sys.exit(1)
                print(json.dumps(db["created"]))
            elif args[3:5] == ["--method", "GET"]:
                key = args[5]
                if key not in db:
                    sys.exit(22)
                row = db[key]
                if key.endswith("/releases?per_page=100"):
                    assert args[6:] == ["--paginate", "--slurp"]
                print(json.dumps(row))
            else:
                sys.exit(23)
        '''))
        gh.chmod(0o700)

    def fixture(self):
        root = f"repos/{REPO}/"
        lang = ("actions", "c-cpp", "javascript-typescript", "python", "rust", "swift")
        current = {"head_sha": SHA, "head_branch": "main", "run_attempt": 1,
                   "status": "completed", "conclusion": "success"}
        repo = {"full_name": REPO}
        runs = []
        db = {}
        for i, name, checks in [(1, "ci", ["CI / main"]), (2, "codeql", [f"CodeQL ({x})" for x in lang])]:
            runs.append(dict(current, id=i, event="push", path=f".github/workflows/{name}.yml",
                             repository=repo, head_repository=repo))
            db[root + f"actions/runs/{i}/jobs?per_page=100"] = {
                "total_count": len(checks), "jobs": [dict(current, name=s, run_id=i) for s in checks],
            }
        db[root + f"actions/runs?branch=main&event=push&head_sha={SHA}&per_page=100"] = {
            "total_count": len(runs), "workflow_runs": runs,
        }
        for name, body in [("backend/Cargo.toml", '[package]\nversion = "2.0.1"'),
                           ("frontend/package.json", '{"version": "2.0.1"}')]:
            db[root + f"contents/{name}?ref={SHA}"] = {
                "encoding": "base64", "content": base64.b64encode(body.encode()).decode(), "type": "file",
            }
        db[root + "actions/workflows/release.yml"] = {"state": "active", "path": ".github/workflows/release.yml"}
        rulesets = []
        for rule_id, name, types in [(5, "release-tags-owner-only", ["creation"]),
                                     (6, "release-tags-immutable", ["update", "deletion"])]:
            spec = {"id": rule_id, "name": name, "target": "tag", "source": REPO, "enforcement": "active"}
            rulesets.append(spec)
            db[root + f"rulesets/{rule_id}"] = dict(
                spec, conditions={"ref_name": {"include": ["refs/tags/v*"], "exclude": []}},
                rules=[{"type": t} for t in types],
            )
        db[root + "rulesets?per_page=100"] = rulesets
        db[root + "git/ref/heads/main"] = {"ref": "refs/heads/main", "object": {"type": "commit", "sha": SHA}}
        db[root + "git/matching-refs/tags/" + TAG] = []
        db[root + "releases?per_page=100"] = [[], [{"tag_name": "v1.99.0", "draft": False, "prerelease": False}]]
        db["user"] = {"login": "MrDabudi"}
        db["created"] = {"ref": "refs/tags/" + TAG, "object": {"type": "commit", "sha": SHA}}
        db[root + "git/ref/tags/" + TAG] = db["created"].copy()
        return db

    def step(self, index, **overrides):
        source = WORKFLOW.read_text() + "\n"
        blocks = re.findall(r"^        run: \|\n((?:          [^\n]*\n|\n)+)", source, re.MULTILINE)
        self.assertEqual(len(blocks), 2)
        (self.root / "replies").write_text(json.dumps(self.db))
        (self.root / "calls").write_text("")
        result = subprocess.run(
            [sys.executable, "-IB", "-c", textwrap.dedent(blocks[index])], cwd=self.root,
            env=self.env | {"GH_TOKEN": "fixture"} | overrides, timeout=15, capture_output=True, text=True,
        )
        self.posts = [args for args in map(json.loads, (self.root / "calls").read_text().splitlines())
                      if args[1] != "GET"]
        return result

    def test_preview_reads_only_then_owner_creates_one_exact_ref(self):
        result = self.step(0)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.posts)
        result = self.step(1)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.posts, [["--method", "POST", f"repos/{REPO}/git/refs", "-f",
                                       "ref=refs/tags/" + TAG, "-f", "sha=" + SHA]])
        self.assertIn(TAG, (self.root / "summary").read_text())

    def test_wrong_event_actor_version_or_ref_stops_before_tag(self):
        for field, value in [("GITHUB_ACTOR", "writer"), ("GITHUB_TRIGGERING_ACTOR", "writer"),
                             ("GITHUB_RUN_ATTEMPT", "2"), ("GITHUB_REPOSITORY", "other/repo"),
                             ("GITHUB_REF", "refs/heads/integration"), ("GITHUB_REF_PROTECTED", "false"),
                             ("GITHUB_EVENT_NAME", "push"), ("VERSION", "2.0.1\ninvalid"),
                             ("VERSION", "v2.0.1"), ("VERSION", "02.0.1"), ("VERSION", "2.0.2")]:
            with self.subTest(field=field, value=value):
                self.assertNotEqual(self.step(0, **{field: value}).returncode, 0)
                self.assertFalse(self.posts)

    def test_rejects_ambiguous_stale_or_failed_checks(self):
        root = f"repos/{REPO}/actions/runs"
        for case in ("missing", "rerun", "failed", "foreign", "stale", "duplicate", "disabled"):
            with self.subTest(case=case):
                self.db = self.fixture()
                runs = self.db[root + f"?branch=main&event=push&head_sha={SHA}&per_page=100"]
                ci = self.db[root + "/1/jobs?per_page=100"]["jobs"][0]
                if case == "missing":
                    jobs = self.db[root + "/2/jobs?per_page=100"]
                    jobs["jobs"].pop()
                    jobs["total_count"] -= 1
                elif case == "rerun":
                    ci["run_attempt"] = 2
                elif case == "failed":
                    ci["conclusion"] = "failure"
                elif case == "foreign":
                    runs["workflow_runs"][0]["head_repository"] = {"full_name": "other/repo"}
                elif case == "stale":
                    runs["workflow_runs"][1]["head_sha"] = "d" * 64
                elif case == "duplicate":
                    runs["workflow_runs"].append(runs["workflow_runs"][0])
                    runs["total_count"] += 1
                else:
                    self.db[f"repos/{REPO}/actions/workflows/release.yml"]["state"] = "disabled_manually"
                self.assertNotEqual(self.step(0).returncode, 0)
                self.assertFalse(self.posts)

    def test_missing_or_inactive_protection_prevents_the_tag(self):
        root = f"repos/{REPO}/rulesets"
        for case in ("absent", "inactive", "exclusion", "wrong-pattern", "deletion"):
            with self.subTest(case=case):
                self.db = self.fixture()
                if case == "absent":
                    self.db[root + "?per_page=100"].pop()
                elif case == "inactive":
                    self.db[root + "/5"]["enforcement"] = "evaluate"
                elif case == "exclusion":
                    self.db[root + "/5"]["conditions"]["ref_name"]["exclude"] = ["refs/tags/" + TAG]
                elif case == "wrong-pattern":
                    self.db[root + "/6"]["conditions"]["ref_name"]["include"] = ["refs/tags/v1.*"]
                else:
                    self.db[root + "/6"]["rules"].pop()
                self.assertNotEqual(self.step(0).returncode, 0)
                self.assertFalse(self.posts)

    def test_rejects_wrong_key_moved_head_conflicts_and_replay(self):
        root = f"repos/{REPO}/"
        for case in ("no-key", "wrong-user", "moved", "tag", "draft", "newer", "api-error"):
            with self.subTest(case=case):
                self.db = self.fixture()
                if case == "wrong-user":
                    self.db["user"]["login"] = "writer"
                elif case == "moved":
                    self.db[root + "git/ref/heads/main"]["object"]["sha"] = "d" * 64
                elif case == "tag":
                    self.db[root + "git/matching-refs/tags/" + TAG].append(self.db["created"])
                elif case in ("draft", "newer"):
                    self.db[root + "releases?per_page=100"][1].append({
                        "draft": case == "draft", "prerelease": False,
                        "tag_name": TAG if case == "draft" else "v10.0.0",
                    })
                elif case == "api-error":
                    del self.db[root + "git/ref/heads/main"]
                result = self.step(1, GH_TOKEN="" if case == "no-key" else "fixture")
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse(self.posts)

    def test_never_repeats_a_write_after_ambiguous_result(self):
        for case in ("timeout", "mismatch"):
            with self.subTest(case=case):
                self.db = self.fixture()
                if case == "timeout":
                    self.db["post_error"] = True
                else:
                    self.db[f"repos/{REPO}/git/ref/tags/{TAG}"] = {"ref": "refs/tags/" + TAG,
                                                                  "object": {"type": "commit", "sha": "f" * 64}}
                self.assertNotEqual(self.step(1).returncode, 0)
                self.assertEqual(len(self.posts), 1)
                calls = (self.root / "calls").read_text().splitlines()
                self.assertEqual(json.loads(calls[-1]), ["--method", "GET", f"repos/{REPO}/git/ref/tags/{TAG}"])
