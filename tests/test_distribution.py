"""Формат дистрибутива и отказы без запуска исполняемых файлов из образца."""

import hashlib
import importlib.util
import json
import pathlib
import subprocess
import sys
import tarfile
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("distribution", ROOT / "scripts/distribution.py")
assert spec and spec.loader
package = importlib.util.module_from_spec(spec)
spec.loader.exec_module(package)


class Distributions(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.binary = self.root / "core"
        self.binary.write_bytes(b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\x00" + bytes(44))
        self.binary.chmod(0o755)
        self.notices = self.root / "RUST-NOTICES.txt"
        self.notices.write_bytes(b"runtime license fixture")

    def test_cli_is_standalone_and_has_neutral_metadata(self):
        artifact = self.root / "cli.tar.gz"
        package.pack_cli(self.binary, "linux-amd64", artifact)
        self.assertTrue(artifact.is_file())
        with tarfile.open(artifact) as bundle:
            self.assertCountEqual(bundle.getnames(), [
                "hermes-analytics/bin/hermes-analytics", "hermes-analytics/hermes-analytics",
                "hermes-analytics/pricing-routes.json", "hermes-analytics/README.md",
                "hermes-analytics/LICENSE", "hermes-analytics/RUST-NOTICES.txt", "hermes-analytics/SHA256SUMS",
            ])
            for item in bundle:
                self.assertTrue(item.isfile())
                self.assertEqual((item.uid, item.gid, item.uname, item.gname, item.mtime), (0, 0, "", "", 0))
                self.assertEqual(item.mode, 0o755 if item.name.endswith("/hermes-analytics") else 0o644)

    def test_missing_or_empty_notices_refuse_packaging(self):
        artifact = self.root / "incomplete.tar.gz"
        self.notices.unlink()
        with self.assertRaises(FileNotFoundError):
            package.pack_cli(self.binary, "linux-amd64", artifact)
        self.notices.touch()
        with self.assertRaisesRegex(ValueError, "лиценз"):
            package.pack_cli(self.binary, "linux-amd64", artifact)
        self.assertFalse(artifact.exists())

    def test_wrong_platform_or_builder_paths_rejected_before_output(self):
        artifact = self.root / "bad.tar.gz"
        for target in ("macos-arm64", "linux-arm64", "linux-unknown"):
            with self.subTest(target=target), self.assertRaisesRegex(ValueError, "платформ"):
                package.pack_cli(self.binary, target, artifact)
            self.assertFalse(artifact.exists())
        self.binary.write_bytes(self.binary.read_bytes() + b"/Users/fixture/.cargo/")
        with self.assertRaisesRegex(ValueError, "путь сборки"):
            package.pack_cli(self.binary, "linux-amd64", artifact)
        self.assertFalse(artifact.exists())

    def test_does_not_replace_an_existing_archive(self):
        artifact = self.root / "taken.tar.gz"
        artifact.write_bytes(b"keep")
        with self.assertRaises(FileExistsError):
            package.pack_cli(self.binary, "linux-amd64", artifact)
        self.assertEqual(artifact.read_bytes(), b"keep")

    def command(self, *args, ok=True):
        result = subprocess.run(
            [sys.executable, "-IB", ROOT / "scripts/distribution.py", *args],
            cwd=self.root, capture_output=True, timeout=15, text=True, check=False,
        )
        self.assertEqual(result.returncode == 0, ok, result.stderr)
        return result.stdout.strip()

    def test_unknown_platform_rejected_before_filesystem_operations(self):
        parts = self.root / "parts"
        with self.assertRaisesRegex(ValueError, "платформ"):
            package.build_part(parts, "linux/other", self.binary)
        self.assertFalse(parts.exists())

    def test_dmg_check_never_accepts_paths_from_arguments(self):
        result = subprocess.run(
            [sys.executable, "-IB", ROOT / "tests/dmg.py", "other.dmg", "2.0.0", "other"],
            cwd=self.root, capture_output=True, timeout=15, text=True, check=False,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("без аргументов", result.stderr)

    def test_artifacts_for_each_target_are_bound_to_this_checkout(self):
        self.command("package", "linux-amd64", self.binary)
        parts = self.root / "out/parts"
        self.assertTrue(parts.is_dir())
        folder, = parts.iterdir()
        release = self.command("version")
        cli = folder / f"Hermes-Analytics-{release}-linux-amd64.tar.gz"
        self.assertTrue(cli.is_file())
        info = json.loads((folder / "BUILD.json").read_bytes())
        self.assertEqual(info["platform"], "linux-amd64")
        self.assertEqual(info["version"], release)
        self.assertEqual(folder.name, f"delivery-{info['revision']}-linux-amd64")
        self.command("package", "linux-amd64", self.binary, ok=False)
        self.command("collect", ok=False)
        self.assertFalse((self.root / "out/release").exists())

    def parts(self):
        self.command("package", "linux-amd64", self.binary)
        original = self.binary.read_bytes()
        self.binary.write_bytes(original[:18] + b"\xb7\x00" + original[20:])
        self.command("package", "linux-arm64", self.binary)
        self.binary.write_bytes(bytes.fromhex("cffaedfe0c000001") + bytes(56))
        disk = self.root / "sample.dmg"
        disk.write_bytes(b"koly" + bytes(508))  # Только проверка формата. Настоящий образ испытывает macOS.
        self.command("package", "macos-arm64", self.binary, "--dmg", disk)
        return self.root / "out/parts"

    def test_complete_set_with_one_public_checksum_file(self):
        self.parts()
        release = package.version()
        self.command("collect")
        target = self.root / "out/release"
        stem = f"Hermes-Analytics-{release}-"
        expected = {stem + end for end in (
            "linux-amd64.tar.gz", "linux-arm64.tar.gz", "macos-arm64.dmg", "macos-arm64-cli.tar.gz",
        )} | {"hermes-analytics.js"}
        self.assertEqual({p.name for p in target.iterdir()}, expected | {"SHA256SUMS"})
        lines = (target / "SHA256SUMS").read_text().splitlines()
        self.assertEqual(lines, [f"{hashlib.sha256((target / k).read_bytes()).hexdigest()}  {k}" for k in sorted(expected)])
        self.command("collect", ok=False)

    def test_no_mixed_revisions_or_tampered_payloads(self):
        parts = self.parts()
        mac, = parts.glob("*-macos-arm64")
        stamp = mac / "BUILD.json"
        disk, = mac.glob("*.dmg")
        for name, data in [
            (stamp, json.dumps(json.loads(stamp.read_bytes()) | {"revision": "a" * 40}).encode()),
            (stamp, json.dumps(json.loads(stamp.read_bytes()) | {"platform": "linux-arm64"}).encode()),
            (stamp, json.dumps(json.loads(stamp.read_bytes()) | {"version": "2.0.0-test"}).encode()),
            (disk, b"different"), (mac / "SHA256SUMS", b""), (mac / "unexpected", b"not shipped"),
        ]:
            old = name.read_bytes() if name.exists() else None
            name.write_bytes(data)
            self.command("collect", ok=False)
            self.assertFalse((self.root / "out/release").exists())
            if old is None:
                name.unlink()
            else:
                name.write_bytes(old)
        (self.root / "disk").write_bytes(disk.read_bytes())
        disk.unlink()
        disk.symlink_to(self.root / "disk")
        self.command("collect", ok=False)
