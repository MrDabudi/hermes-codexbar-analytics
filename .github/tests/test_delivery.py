"""Выполняем настоящие shell-шаги публикации с синтетическими файлами и без доступа к GitHub."""

import hashlib
import json
import pathlib
import re
import subprocess
import tempfile
import textwrap
import unittest

WORKFLOWS = pathlib.Path(__file__).resolve().parents[1] / "workflows"


def step(workflow, command):
    # Берём только литеральный блок run, не интерпретируем YAML и выражения Actions в тесте.
    source = (WORKFLOWS / workflow).read_text() + "\n"
    blocks = re.findall(r"^        run: \|\n((?:          [^\n]*\n|\n)+)", source, re.MULTILINE)
    script, = [textwrap.dedent(block) for block in blocks if command in block]
    return script


# При любом неожиданном запросе — отказ. Никаких токенов, вызовов gh или чтения рабочего профиля.
FIXTURE = r'''
gh() {
  case "$*" in
    "api --paginate --slurp repos/fixture/release/releases?per_page=100") printf '%s\n' "$PAGES" ;;
    "release create v2.0.0 "*" --verify-tag --draft --prerelease=false "*) echo draft ;;
    "api repos/fixture/release/releases/42")
      if [[ -e $RUNNER_TEMP/published ]]; then printf '%s\n' "$PUBLIC"; else printf '%s\n' "$DRAFT"; fi ;;
    "api --method PATCH repos/fixture/release/releases/42 -F draft=false -F prerelease=false -f make_latest=true --silent")
      echo publish; touch "$RUNNER_TEMP/published" ;;
    "api repos/fixture/release/releases/latest") printf '%s\n' "$PUBLIC" ;;
    "release download v2.0.0 --dir $RUNNER_TEMP/verify")
      cp ./* "$RUNNER_TEMP/verify/"
      if [[ $DAMAGE == yes ]]; then echo damaged >> "$RUNNER_TEMP/verify/hermes-analytics.js"; fi ;;
    *) return 90 ;;
  esac
}
'''


class Delivery(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.dist = self.root / "dist"
        self.dist.mkdir()
        self.env = {
            "HOME": tmp.name, "RUNNER_TEMP": tmp.name, "PATH": "/bin:/usr/bin:/sbin:/usr/sbin", "TAG": "v2.0.0",
            "GH_REPO": "fixture/release", "GITHUB_REPOSITORY": "fixture/release", "GITHUB_SHA": "a" * 64,
            "MANIFEST": "b" * 64, "DIGEST": "sha256:" + "c" * 64, "DAMAGE": "no",
        }

    def run_step(self, command, **env: str):
        return subprocess.run(
            ["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", FIXTURE + step("release.yml", command)],
            env=self.env | env, cwd=self.root, capture_output=True, text=True, timeout=10, check=False,
        )

    def test_release_order_and_pagination(self):
        for pages, ok in [([[]], True), ([["v1.99.0"]], True), ([["v1.0.0"], ["v2.0.0"]], False),
                          ([["v2.0.1"]], False), ([["v10.0.0"]], False)]:
            with self.subTest(pages=pages):
                values = [[{"tag_name": tag, "draft": False, "prerelease": False} for tag in page] for page in pages]
                result = self.run_step("def version:", PAGES=json.dumps(values))
                self.assertEqual(result.returncode == 0, ok, result.stderr)

    def test_registry_rejects_moved_platform_before_index(self):
        # Локальная ссылка после push осталась на A, а реестр уже отвечает B.
        fixture = r'''
docker() {
  case "$*" in
    "tag "*|"push "*) return 0 ;;
    "buildx imagetools inspect "*) echo "$MOVED" ;;
    "image inspect "*) printf '[{"RepoDigests":["%s@%s"]}]\n' "$IMAGE" "$DIGEST" ;;
    "buildx imagetools create "*) echo created; return 90 ;;
    *) return 91 ;;
  esac
}
'''
        result = subprocess.run(
            ["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", fixture + step("release.yml", "docker push")],
            env=self.env | {"MOVED": "sha256:" + "d" * 64, "SHA": "a" * 64, "IMAGE": "example.invalid/test"},
            cwd=self.root, capture_output=True, text=True, timeout=10, check=False,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("created", result.stdout)

    def publish(self, damage=None):
        names = ["Hermes-Analytics-2.0.0-" + part for part in (
            "linux-amd64.tar.gz", "linux-arm64.tar.gz", "macos-arm64-cli.tar.gz", "macos-arm64.dmg",
        )] + ["hermes-analytics.js"]
        files = {name: name.encode() for name in names}
        files["SHA256SUMS"] = "".join(f"{hashlib.sha256(files[n]).hexdigest()}  {n}\n" for n in names).encode()
        for name, data in files.items():
            (self.dist / name).write_bytes(data)
        assets = [{"name": n, "state": "uploaded", "size": len(v), "digest": "sha256:" + hashlib.sha256(v).hexdigest()}
                  for n, v in files.items()]
        draft = {"id": 42, "tag_name": "v2.0.0", "assets": assets, "draft": True, "prerelease": False}
        if damage == "local":
            (self.dist / names[0]).write_bytes(b"not the binary")
        if damage == "extra":
            (self.dist / ".extra").touch()
        if damage == "upload":
            assets[0]["digest"] = "sha256:" + "0" * 64
        public = draft | {"draft": False, "immutable": damage != "mutable"}
        return self.run_step(
            "gh release create", PAGES=json.dumps([[draft]]), DRAFT=json.dumps(draft), PUBLIC=json.dumps(public),
            MANIFEST=hashlib.sha256(files["SHA256SUMS"]).hexdigest(), DAMAGE="yes" if damage == "download" else "no",
        )

    def test_draft_verified_before_publish_and_download(self):
        result = self.publish()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("draft\npublish\n", result.stdout)
        self.assertTrue((self.root / "verify/SHA256SUMS").is_file())

    def test_bad_input_never_creates_draft(self):
        for key in ("local", "extra"):
            with self.subTest(key=key):
                result = self.publish(key)
                self.assertNotEqual(result.returncode, 0)
                self.assertNotIn("draft", result.stdout)

    def test_bad_upload_never_becomes_public(self):
        result = self.publish("upload")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("draft", result.stdout)
        self.assertNotIn("publish", result.stdout)

    def test_public_readback_must_be_immutable(self):
        result = self.publish("mutable")
        self.assertIn("publish", result.stdout)
        self.assertNotEqual(result.returncode, 0)

    def test_corrupt_download_fails_verification(self):
        result = self.publish("download")
        self.assertTrue((self.root / "verify/hermes-analytics.js").is_file())
        self.assertNotEqual(result.returncode, 0)
