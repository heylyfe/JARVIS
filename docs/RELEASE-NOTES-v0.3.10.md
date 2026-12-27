# Jarvis v0.3.10

Jarvis v0.3.10 makes uninstall clean up rotated logs, makes the browser-only settings server stop its engine when it closes, and makes microphone and speaker errors clearer. It includes all v0.3.9 changes.

## What changed for you

- **Uninstall removes rotated logs:** `pill-events.jsonl.*`, `engine.log.*` and `engine-<id>.log*` backups are now removed on Linux and Windows, including extra backups beyond `.1`. `settings.json` (with its `.bak` and `.corrupt` backups), `llama-api-key.txt`, models, engines and any partial download stay. The install and uninstall docs now match this behavior.
- **Browser-only settings server stops its engine:** On Linux, Ctrl+C or a plain `kill` on a browser-only settings server (`--open` or the WebKitGTK fallback) now stops the Echo task and every engine that server started. The engine log records `Engine stopped.`. Closing the native window hides it to the tray and keeps an engine running; Quit from the tray stops engines. If the tray icon could not start, closing the window stops engines too.
- **Plain microphone and speaker errors:** Console errors now start with `Microphone problem:` or `Speaker problem:` instead of `audio input:` or `audio output:`.

## Still needs a hand test on a Windows PC

- Uninstall with extra rotated log files, and confirm the kept settings, backups, models and engines.
- Start a browser-only settings server with `--open`, then click Stop engine before closing it. (On Windows, a forced close cannot run cleanup.)
- Unplug a real microphone and confirm the one plain device error starts with `Microphone problem:`.
- Retest the v0.3.9 and v0.3.8 items in [TESTING-WINDOWS.md](TESTING-WINDOWS.md).

## Files

- **Windows**: `Jarvis-v0.3.10-windows-x64.zip`
- **Linux**: `Jarvis-v0.3.10-linux-x64.zip` (no `fr-de.tzf`; English listening works with `en-ru-uk.tzf`)

Sizes and SHA-256 are listed in the GitHub release notes for v0.3.10.
