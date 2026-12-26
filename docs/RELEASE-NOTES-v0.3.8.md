# Jarvis v0.3.8

Jarvis v0.3.8 makes short questions heard, keeps downloads and settings safe across restarts and screens, and stops Echo cleanly on a panic stop or quit.

## Voice: the q-moon fix

- A short question said right away, with no pause before the first word (for example "How far away is the moon?"), was not heard: the speech detector needs a little silence before speech.
- The TinyASR worker now adds 600 ms of lead silence itself and shifts the word times back. The phrase works again without replacing it.
- The rebuilt `tinyasr-worker.exe` and the English TinyASR and Silero VAD models are inside the Windows zip under `voice\`. Both zips are checked at build time: the worker and model files packed in the zip must match the built files by SHA-256.

## Downloads

- A download stopped by closing the app mid-file resumes from where it stopped instead of starting again from zero.
- A download stopped by a full disk keeps its partial file. After you free space, Retry resumes from where it stopped.
- If the download finished but the file could not be unpacked or moved into place, the checked file is kept. Retry uses it without downloading it again.
- A complete partial file left on disk is checked by SHA-256 and reused when it is still valid.

## Model checker

- A catalog model file is checked by size, header and its GGUF identity. A file with the right size but the wrong model is now reported plainly: "The file has the right size but holds a different model."
- A folder the checker cannot read is now an error ("Cannot read folder ..."), not an empty result. Unreadable subfolders are listed in the report.

## Settings and engine

- Two settings screens open at once now see each other's saves. A read reloads the settings file from disk, so an older screen cannot overwrite newer values with old ones.
- If the engine dies while a download is running, the watchdog records the exit but does not restart the engine until the download ends. It then restarts it once, so it cannot fight files that are being installed.
- Tray Quit and closing the window now send Echo a stop request before stopping the engines. A running screen task does not keep clicking after Jarvis exits.

## Echo

- Panic stop while a screen task is mid-click now keeps a click that landed after the stop for "Undo last action", and runs no later steps or clicks.
- Quiet hours across midnight, and a timer set during quiet hours, are covered by tests: the timer confirms and rings silently on the pill while quiet hours are on.

## Downloads

- **Windows**: `Jarvis-v0.3.8-windows-x64.zip`
- **Linux**: `Jarvis-v0.3.8-linux-x64.zip` (no `fr-de.tzf`; English listening works with `en-ru-uk.tzf`)

## Needs a retest on a real Windows PC with these zips

- The q-moon fix in the rebuilt Windows `tinyasr-worker.exe`: say "How far away is the moon?" right away, and test wake word and push-to-talk with the included voice files.
- Echo panic stop mid-click and tray Quit during a live screen task, with the real Echo client, UIA clicks and overlay.
- The native Windows settings window with two settings screens open at once, tray Quit, the installer and voice files.
- Download resume after closing Jarvis Settings mid-file and after a disk-full stop on Windows; the model checker with a right-size wrong-model file; and the engine watchdog waiting for a download to end before a restart.

The Linux zip was installed into a clean home and checked: About shows 0.3.8 and the engine starts.
