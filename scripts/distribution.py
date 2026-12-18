"""Поставка готовых файлов. Не читает домашний каталог и не обращается к сети."""

import argparse
import gzip
import hashlib
import io
import json
import re
import subprocess
import tarfile
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PLATFORMS = ("linux-amd64", "linux-arm64", "macos-arm64")


def version():
    rust = tomllib.loads((ROOT / "backend/Cargo.toml").read_text())["package"]["version"]
    web = json.loads((ROOT / "frontend/package.json").read_bytes())["version"]
    if rust != web or not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", rust):
        raise ValueError("Версии Rust и React должны совпадать и иметь вид X.Y.Z")
    return rust


def validate_binary(data, platform):
    if platform == "macos-arm64":
        valid = data[:8] == bytes.fromhex("cffaedfe0c000001")
    else:
        machine = {"linux-amd64": 62, "linux-arm64": 183}.get(platform)
        valid = (machine is not None and data[:6] == b"\x7fELF\x02\x01"
                 and int.from_bytes(data[18:20], "little") == machine)
    if not valid or len(data) < 64:
        raise ValueError("Бинарник не соответствует платформе")
    if any(fragment in data for fragment in (b"/Users/", b"/home/runner/", b"/private/var/folders/")):
        raise ValueError("В программе остался частный путь сборки")


def checksums(files):
    return "".join(f"{hashlib.sha256(files[k]).hexdigest()}  {k}\n" for k in sorted(files)).encode()


def pack_cli(binary, platform, artifact):
    core = binary.read_bytes()
    validate_binary(core, platform)
    files = {
        "bin/hermes-analytics": core,
        "hermes-analytics": (ROOT / "scripts/report.sh").read_bytes().replace(b"@VERSION@", version().encode()),
        "pricing-routes.json": (ROOT / "backend/pricing-routes.json").read_bytes(),
        "README.md": (ROOT / "docs/cli.md").read_bytes(),
        "LICENSE": (ROOT / "LICENSE").read_bytes(),
        "RUST-NOTICES.txt": binary.with_name("RUST-NOTICES.txt").read_bytes(),
    }
    if not files["RUST-NOTICES.txt"].strip():
        raise ValueError("Отсутствуют лицензии зависимостей")
    files["SHA256SUMS"] = checksums(files)
    # Не переносим uid, имя владельца, локальный путь и время сборки в tar или заголовок gzip.
    with (
        artifact.open("xb") as output,
        gzip.GzipFile(filename="", fileobj=output, mode="wb", mtime=0) as gz,
        tarfile.open(fileobj=gz, mode="w", format=tarfile.USTAR_FORMAT) as tar,
    ):
        for name, data in sorted(files.items()):
            info = tarfile.TarInfo("hermes-analytics/" + name)
            info.size = len(data)
            info.mode = 0o755 if name.endswith("hermes-analytics") else 0o644
            tar.addfile(info, io.BytesIO(data))


def names(platform, release):
    stem = f"Hermes-Analytics-{release}-{platform}"
    if platform == "macos-arm64":
        return [stem + "-cli.tar.gz", stem + ".dmg", "hermes-analytics.js"]
    return [stem + ".tar.gz"]


def revision():
    return subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, check=True, text=True, capture_output=True, timeout=15,
    ).stdout.strip()


def build_part(parts, requested, binary, disk=None):
    # В пути используем константу платформы, а не строку, переданную вызывающей стороной.
    platform = next((name for name in PLATFORMS if name == requested), None)
    if platform is None:
        raise ValueError("Неизвестная платформа поставки")
    release, sha = version(), revision()
    files = names(platform, release)
    target = parts / f"delivery-{sha}-{platform}"
    parts.mkdir(parents=True, exist_ok=True)
    if target.exists() or target.is_symlink():
        raise FileExistsError("Пакет уже существует")
    with tempfile.TemporaryDirectory(dir=parts) as temp:
        work = Path(temp)
        pack_cli(binary, platform, work / files[0])
        if platform == "macos-arm64":
            if not disk or disk.is_symlink() or not disk.is_file():
                raise ValueError("Нет проверенного образа Mac")
            image = disk.read_bytes()
            if len(image) < 512 or image[-512:-508] != b"koly":
                raise ValueError("Неверный формат DMG")
            (work / files[1]).write_bytes(image)
            (work / files[2]).write_bytes((ROOT / "frontend/codexbar/hermes-analytics.js").read_bytes())
        payload = {name: (work / name).read_bytes() for name in files}
        stamp = {"revision": sha, "version": release, "platform": platform}
        (work / "BUILD.json").write_text(json.dumps(stamp) + "\n")
        (work / "SHA256SUMS").write_bytes(checksums(payload))
        work.rename(target)
    return target


def collect(parts, target):
    release, sha = version(), revision()
    expected = {f"delivery-{sha}-{p}": p for p in PLATFORMS}
    if parts.is_symlink() or {d.name for d in parts.iterdir()} != set(expected):
        raise ValueError("Нужны три комплекта одной ревизии")
    if target.exists() or target.is_symlink():
        raise FileExistsError("Выпуск уже собран")
    payload = {}
    for folder, platform in expected.items():
        part = parts / folder
        files = names(platform, release)
        if part.is_symlink() or {f.name for f in part.iterdir()} != set(files) | {"BUILD.json", "SHA256SUMS"}:
            raise ValueError("Неожиданный состав комплекта")
        if any(f.is_symlink() or not f.is_file() or f.stat().st_nlink != 1 for f in part.iterdir()):
            raise ValueError("Вместо файла обнаружена ссылка или каталог")
        stamp = json.loads((part / "BUILD.json").read_bytes())
        if stamp != {"revision": sha, "platform": platform, "version": release}:
            raise ValueError("Не совпадают платформа, версия или коммит")
        data = {k: (part / k).read_bytes() for k in files}
        if not all(data.values()) or checksums(data) != (part / "SHA256SUMS").read_bytes():
            raise ValueError("Нарушена целостность комплекта")
        payload.update(data)
    if payload["hermes-analytics.js"] != (ROOT / "frontend/codexbar/hermes-analytics.js").read_bytes():
        raise ValueError("Не совпадает плагин CodexBar")
    payload["SHA256SUMS"] = checksums(payload)
    with tempfile.TemporaryDirectory(dir=target.parent) as temp:
        for key, raw in payload.items():
            (Path(temp) / key).write_bytes(raw)
        Path(temp).rename(target)
    return target


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    actions.add_parser("version")
    actions.add_parser("collect")
    build = actions.add_parser("package")
    build.add_argument("platform", choices=PLATFORMS)
    build.add_argument("binary", type=Path)
    build.add_argument("--dmg", type=Path)
    args = parser.parse_args()
    if args.action == "version":
        print(version())
    elif args.action == "collect":
        print(collect(Path("out/parts"), Path("out/release")))
    else:
        print(build_part(Path("out/parts"), args.platform, args.binary, args.dmg))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Ошибка поставки: {error}") from None
