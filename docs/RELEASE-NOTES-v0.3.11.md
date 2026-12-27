# Jarvis v0.3.11

Jarvis v0.3.11 fixes short TinyASR questions that could fail with an empty transcript, keeps the voice host alive when the microphone is lost or the default input changes, and makes installer failures clear. It includes all v0.3.10 changes.

## What changed for you

- **Short questions no longer fail with TinyASR:** When the full-context pass returned an empty transcript (for example "How far away is the moon?" starting straight away), the worker now retries the clip in streaming mode instead of failing the turn with an empty final transcript. This is in the rebuilt `tinyasr-worker` for Linux and Windows, and the release build checks the worker's SHA-256.
- **Lost microphone reports once and reopens the input:** Unplugging or disabling the microphone, or changing the default input device while listening, now prints one plain `Microphone problem:` error and keeps the host running. The host retries capture every 200 ms and resumes listening when a device is back, instead of exiting. This is in the Linux and Windows host.
- **Voice errors print in the console again:** Console errors keep their plain `Microphone problem:` and `Speaker problem:` text and now print even when the pill is visible (the pill shows its short fixed reason). Speech errors such as an empty transcript print their plain message too; cancelled turns stay quiet. This is in the Linux and Windows host.
- **Clearer install failures and uninstall cleanup:** `install.ps1` checks that the destination `voice` is not a file before it copies any programs. A locked program reports `Could not install ...` with a close-JARVIS hint and stays in place; files copied before it may already be updated. `uninstall.ps1` and `uninstall.sh` also remove `jarvis-window.log`.
- **Docs match the code:** The close-window/tray wording and the Linux runtime notes were corrected.

## Still needs a hand test on a Windows PC

- Ask a short question with TinyASR (for example "How far away is the moon?" starting straight away) and confirm it answers instead of failing.
- Unplug or disable the USB microphone, and change the default input device, while the host is listening. Confirm one plain `Microphone problem:` error, no host exit, and that the next command works after reconnecting.
- Lose the speaker and confirm the console line starts `Speaker problem:` while the pill is visible.
- Run `install.ps1` with `jarvis-host.exe` running and with a file named `voice`, and confirm the clear error and unchanged old install.
- Uninstall with `jarvis-window.log` and extra rotated logs, and confirm they are removed while settings, models and engines stay.
- Retest the v0.3.10, v0.3.9 and v0.3.8 items in [TESTING-WINDOWS.md](TESTING-WINDOWS.md).

## Files

- **Windows**: `Jarvis-v0.3.11-windows-x64.zip`
- **Linux**: `Jarvis-v0.3.11-linux-x64.zip` (no `fr-de.tzf`; English listening works with `en-ru-uk.tzf`)

Sizes and SHA-256 are listed in the GitHub release notes for v0.3.11.
