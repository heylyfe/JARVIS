#!/usr/bin/env python3
"""Check the Linux release workflow strips every shipped binary."""

from pathlib import Path
import re

root = Path(__file__).resolve().parent.parent
workflow = (root / ".github/workflows/release.yml").read_text(encoding="utf-8")

strip_match = re.search(
    r"for name in ([^;]+); do\n\s+strip --strip-all \"target/release/\$name\"",
    workflow,
)
assert strip_match, "Linux release workflow does not strip shipped binaries"

stripped = set(strip_match.group(1).split())
shipped = set()
for name in ("jarvis-settings", "jarvis-settings-window", "jarvis-pill-demo", "desktop-agent"):
    if f'install -m 0755 "target/release/$name" "$stage/$name"' not in workflow:
        raise AssertionError(f"{name} is not copied from target/release into the Linux zip")
    shipped.add(name)
for name in (
    "jarvis-host",
    "tinyasr-worker",
    "espeak-ng-worker",
    "transcribe-worker",
):
    if f"install -m 0755 target/release/{name} \"$stage" not in workflow:
        raise AssertionError(f"{name} is not copied from target/release into the Linux zip")
    shipped.add(name)

assert stripped == shipped, f"strip list {sorted(stripped)} != shipped {sorted(shipped)}"
assert "voice/fr-de.tzf" not in stripped
assert "fr-de.tzf" in workflow, "French model guard was removed"
print(f"release strip check ok: {len(stripped)} Linux binaries")
