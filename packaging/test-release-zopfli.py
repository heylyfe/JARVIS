#!/usr/bin/env python3
"""Check the release zopfli step and, when zopfli is installed, its round-trip."""
import hashlib
import importlib.util
import pathlib
import shutil
import subprocess
import sys
import tempfile
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def check_workflow() -> None:
    release = (ROOT / ".github/workflows/release.yml").read_text()
    for platform, command in (
        ("windows", "python packaging/recompress-zip.py"),
        ("linux", "python3 packaging/recompress-zip.py"),
    ):
        if command not in release:
            raise SystemExit(f"release workflow does not recompress the {platform} zip")
    if "packaging/recompress-zip.py" not in release:
        raise SystemExit("release workflow does not call packaging/recompress-zip.py")


def check_roundtrip() -> None:
    if importlib.util.find_spec("zopfli") is None:
        print("zopfli not installed; workflow check only")
        return
    script = ROOT / "packaging/recompress-zip.py"
    with tempfile.TemporaryDirectory() as temp:
        target = pathlib.Path(temp) / "Jarvis-test.zip"
        payload = (b"JARVIS voice pack test payload. " * 4000) + bytes(range(256))
        with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=1) as z:
            z.writestr("README.txt", "hello")
            z.writestr("install.sh", "#!/bin/sh\nexit 0\n")
            entry = zipfile.ZipInfo("voice/en-ru-uk.tzf")
            entry.compress_type = zipfile.ZIP_DEFLATED
            entry.external_attr = 0o644 << 16
            z.writestr(entry, payload)
        with zipfile.ZipFile(target) as z:
            external = {i.filename: i.external_attr for i in z.infolist()}
            hashes = {
                name: hashlib.sha256(z.read(name)).hexdigest()
                for name in z.namelist()
            }
        before = target.stat().st_size
        result = subprocess.run(
            [sys.executable, str(script), str(target)],
            capture_output=True,
            text=True,
            check=True,
        )
        if "voice/en-ru-uk.tzf" not in result.stdout:
            raise SystemExit(f"script did not report the pack: {result.stdout}")
        with zipfile.ZipFile(target) as z:
            if z.testzip() is not None:
                raise SystemExit("rewritten zip is corrupt")
            if z.namelist() != list(hashes):
                raise SystemExit("entry list changed")
            for name, digest in hashes.items():
                if hashlib.sha256(z.read(name)).hexdigest() != digest:
                    raise SystemExit(f"{name} changed content")
                if z.getinfo(name).external_attr != external[name]:
                    raise SystemExit(f"{name} changed permissions")
            if z.getinfo("voice/en-ru-uk.tzf").compress_type != zipfile.ZIP_DEFLATED:
                raise SystemExit("pack is not deflated")
        if target.stat().st_size > before:
            raise SystemExit("recompressed test zip grew")
        print(f"zopfli round-trip ok: {before} -> {target.stat().st_size} bytes")


def check_no_french_pack() -> None:
    text = (ROOT / ".github/workflows/release.yml").read_text()
    if "fr-de.tzf" not in text:
        raise SystemExit("release workflow lost its fr-de.tzf guard")


if __name__ == "__main__":
    check_workflow()
    check_no_french_pack()
    check_roundtrip()
    print("release zopfli checks passed")
