"""Открываем ровно образ своего запуска и проверяем копию из него, не рабочую установку."""

import os
import pathlib
import plistlib
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[1]


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=180, **kwargs)


def verify():
    work = pathlib.Path.cwd()
    image, source = work / "distribution.dmg", work / "rc"
    version = tomllib.loads((ROOT / "backend/Cargo.toml").read_text())["package"]["version"]
    if source.is_symlink() or not source.is_dir() or (source / "app").is_symlink() or not (source / "app").is_dir():
        raise SystemExit("Нет исходного комплекта Mac")
    if not image.is_file() or image.is_symlink():
        raise SystemExit("Нет образа текущего комплекта Mac")
    run("hdiutil", "verify", "-quiet", image)
    with tempfile.TemporaryDirectory() as folder:
        base = pathlib.Path(folder)
        volume, copy = base / "disk", base / "Applications/Hermes Analytics.app"
        volume.mkdir()
        run("hdiutil", "attach", "-quiet", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", volume, image)
        try:
            assert os.path.ismount(volume)
            assert (volume / "Applications").is_symlink()
            assert os.readlink(volume / "Applications") == "/Applications"
            assert {p.name for p in volume.iterdir() if not p.name.startswith(".")} == {
                "Applications", "Hermes Analytics.app", "README.txt",
            }
            assert (volume / "README.txt").read_bytes() == (ROOT / "desktop/README.txt").read_bytes()
            app = volume / copy.name
            assert not app.is_symlink() and not any(p.is_symlink() for p in app.rglob("*"))
            shutil.copytree(app, copy)
        finally:
            run("hdiutil", "detach", "-quiet", volume)
        assert not os.path.ismount(volume)
        content = copy / "Contents"
        info = plistlib.loads((content / "Info.plist").read_bytes())
        assert info["CFBundleShortVersionString"] == version == info["CFBundleVersion"]
        assert info["CFBundleIdentifier"] == "io.github.mrdabudi.hermes-analytics"
        assert info["LSMinimumSystemVersion"] == "14.0"
        assert info["LSFileQuarantineEnabled"] is True
        assert not info.get("NSAppTransportSecurity", {}).get("NSAllowsArbitraryLoads")
        assert info["CFBundleExecutable"] == "Hermes Analytics"
        main = content / "MacOS/Hermes Analytics"
        helpers, resources = content / "Helpers", content / "Resources"
        run("codesign", "--verify", "--deep", "--strict", copy)
        for item in (main, helpers / "hermes-analytics", helpers / "confirm-owner"):
            assert os.access(item, os.X_OK)
            run("lipo", item, "-verify_arch", "arm64")
            run("codesign", "--verify", "--strict", item)
        assert (resources / "AppIcon.icns").read_bytes().startswith(b"icns")
        for name in ("hermes-analytics", "confirm-owner"):
            assert (helpers / name).read_bytes() == (source / "app" / name).read_bytes()
        expected = {p.relative_to(source / "app") for p in (source / "app").rglob("*") if p.is_file()}
        bundled = expected - {pathlib.Path("hermes-analytics"), pathlib.Path("confirm-owner")}
        for item in bundled:
            assert (resources / item).read_bytes() == (source / "app" / item).read_bytes()
        assert (resources / "hermes-analytics.js").read_bytes() == (ROOT / "frontend/codexbar/hermes-analytics.js").read_bytes()
        files = {main, helpers / "hermes-analytics", helpers / "confirm-owner", content / "Info.plist",
                 content / "_CodeSignature/CodeResources", resources / "hermes-analytics.js", resources / "AppIcon.icns"}
        assert {p for p in copy.rglob("*") if p.is_file()} == files | {resources / item for item in bundled}
        for file in content.rglob("*"):
            assert file.stat().st_mode & 0o004 and not file.stat().st_mode & 0o022, file.name
            if file.is_file():
                data = file.read_bytes()
                assert file.suffix not in {".db", ".sqlite", ".map", ".env", ".key"}
                assert not any(s in data for s in (b"/Users/", b"/home/runner/", b"/private/var/folders/")), file.name
        run(sys.executable, "-IB", ROOT / "tests/desktop.py", helpers, resources)
        run(sys.executable, "-IB", ROOT / "tests/desktop.py", helpers, resources, "--window")
        print("DMG: read-only mount, application copy, signatures, isolated service and WebKit: OK")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Запустите без -O")
    if len(sys.argv) != 1:
        sys.exit("Запускайте проверку без аргументов в рабочем каталоге сборки")
    verify()
