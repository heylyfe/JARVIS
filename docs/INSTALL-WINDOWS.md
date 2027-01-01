# Install Jarvis on Windows

## Install from the release zip

1. Download `Jarvis-v0.3.13-windows-x64.zip` from the GitHub Releases page.
2. Extract it to any folder (a folder with a space in its path is fine).
3. Open PowerShell in that folder and run:

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
& "$env:LOCALAPPDATA\Jarvis\jarvis-settings.exe"
```

`install.ps1` copies `jarvis-settings.exe`, `jarvis-settings-window.exe`,
`jarvis-host.exe`, `jarvis-pill-demo.exe` and `desktop-agent.exe` to
`%LOCALAPPDATA%\Jarvis`, copies the readme, Echo and voice notices, `SBOM.md`
and `ECHO.md` beside them, and copies the `voice\` folder (the TinyASR, eSpeak
NG and transcribe.cpp workers, `en-ru-uk.tzf`, `silero_vad.onnx` and
`silero-vad-v6.2-F32.gguf`) to `%LOCALAPPDATA%\Jarvis\voice`. It also adds **Jarvis Settings** to the Start
menu. The settings screen opens in its own native window with the LyfeOS look,
with a tray icon for Open settings, Start engine, Stop engine, Unload model
and Quit. Closing the window hides it to the tray; Quit stops a running engine
and exits. Add `--open` to `jarvis-settings.exe` to open the page in the
default browser for debugging. Before you close a browser-only server on
Windows, click Stop engine in the page: a forced close cannot run cleanup.
After the first time, use the Start menu
shortcut; it opens no terminal window. Both settings programs are
GUI-subsystem programs, and engines are started headless with
`CREATE_NO_WINDOW`.

No extra DLL or resource file is needed. The release programs use the static
C runtime, and the settings page files are built into `jarvis-settings.exe`.
The native window uses the WebView2 Runtime that comes with Windows 10 and 11.

If you run `install.ps1` from a source checkout instead of the release zip, it
builds the programs with Cargo (Rust 1.85 or newer, stable MSVC toolchain).
Building `transcribe-worker` from source also needs CMake and the MSVC C++
compiler. `install.ps1` is safe to run again.

## Voice host

The Windows zip includes the TinyASR, eSpeak NG and transcribe.cpp workers and
the English TinyASR and Silero VAD models. After `install.ps1`, start the host
from PowerShell either with no worker flags (it finds `%LOCALAPPDATA%\Jarvis\voice\`
and uses the speech model picked in **Settings → Brain → Listening**) or with
the explicit TinyASR files:

```powershell
$J = "$env:LOCALAPPDATA\Jarvis"
& "$J\jarvis-host.exe" run --enabled `
  --tinyasr-worker "$J\voice\tinyasr-worker.exe" `
  --tinyasr-model "$J\voice\en-ru-uk.tzf" `
  --tinyasr-vad "$J\voice\silero_vad.onnx" `
  --espeak-worker "$J\voice\espeak-ng-worker.exe"
```

Those `--tinyasr-*` flags force TinyASR and override the speech model saved in
Settings. The host opens the default microphone at startup. In **Settings →
Brain → Listening**, Cohere Transcribe 2 Nano (default, about 528 MB) is
downloaded from Hugging Face with size and SHA-256 checks and listens in English
and French; Cohere Transcribe 2 and Qwen3-ASR 1.7B also listen in French;
Parakeet Ultra is English only because it cannot be told which language to
expect; TinyASR is the included GPL worker. If the chosen model, worker or
Silero VAD file is missing or broken, JARVIS listens with TinyASR and says so
in plain words in Settings and in the log. French speech works with eSpeak NG;
TinyASR listening in French needs the optional `fr-de.tzf` pack and
`--tinyasr-french-model` (not in the zip). The workers and TinyASR model are
GPL-3.0-or-later; Silero VAD and transcribe.cpp are MIT; the speech models are
Apache-2.0 or CC-BY-4.0; see `TINYASR-LICENSE`, `ESPEAK-NG-LICENSE`,
`SILERO-VAD-LICENSE`, `APACHE-2.0-LICENSE`, `CC-BY-4.0-LICENSE`,
`TRANSCRIBE-CPP-LICENSE`, `SBOM.md` and `THIRD_PARTY.md`. If you run
`install.ps1` from a source checkout, it does not build or copy the voice
files; build the workers from `jarvis\services\voice-tinyasr`,
`jarvis\services\voice-espeak` and `jarvis\services\voice-transcribe` (CMake
and a C++ compiler) and see `docs\JARVIS-VOICE-WINDOWS.md` for TinyASR model
files and hashes.

## Echo desktop agent

Echo stays **off** by default. Turn on Settings -> Echo, pick a main brain and
download its model, then start the agent:

```powershell
& "$env:LOCALAPPDATA\Jarvis\desktop-agent.exe" serve
```

It starts from the same folder as Jarvis (`%APPDATA%\Jarvis\settings.json`)
with no extra flags and uses the shared main brain, bigger brain (when picked),
engine and llama.cpp port from Jarvis settings. It downloads no model and starts
no engine itself. The control endpoint is
`%APPDATA%\Jarvis\control-8765.json`; history and macros are in
`%APPDATA%\Jarvis\echo`. See `ECHO.md` in the zip (and in the install folder)
for the optional environment variables and what to try.

## Where things live

- Programs: `%LOCALAPPDATA%\Jarvis\jarvis-settings.exe`,
  `jarvis-settings-window.exe`, `jarvis-host.exe`, `jarvis-pill-demo.exe`,
  `desktop-agent.exe`, `uninstall.ps1`, `README.txt`, `ECHO-LICENSE`,
  `ECHO-GATE-LICENSE`, `TINYASR-LICENSE`, `ESPEAK-NG-LICENSE`,
  `SILERO-VAD-LICENSE`, `APACHE-2.0-LICENSE`, `CC-BY-4.0-LICENSE`,
  `TRANSCRIBE-CPP-LICENSE`, `THIRD_PARTY.md`, `SBOM.md`, `ECHO.md`.
- Voice files: `%LOCALAPPDATA%\Jarvis\voice\tinyasr-worker.exe`,
  `espeak-ng-worker.exe`, `transcribe-worker.exe`, `en-ru-uk.tzf`,
  `silero_vad.onnx`, `silero-vad-v6.2-F32.gguf`. Speech models downloaded in
  Settings go to `%LOCALAPPDATA%\Jarvis\models\speech`.
- Start menu shortcut: `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Jarvis Settings.lnk`.
- Settings: `%APPDATA%\Jarvis\settings.json`. Each save also keeps `settings.json.bak`; a corrupt or half-written file is restored from that backup and kept as `settings.json.corrupt`. A file with an unknown newer version is left unchanged and reports a clear error.
- API key and engine logs: next to the settings file. Engine logs rotate at 1 MB to a single `.1` file; `pill-events.jsonl` rotates at 64 KiB to `pill-events.jsonl.1`.
- Runtime files in `%APPDATA%\Jarvis`: `voice-timers.json` (timers and
  reminders), `echo-jobs.json` (Echo job cards), optional `desktop-agent.json`,
  `control-*.json` while the agent runs, `pill-events.jsonl`, and the `echo`
  folder (history and macros). `engine.log`, `jarvis-window.log` (window
  helper error log) and `settings.json.lock` also live there; an empty lock
  file left behind is stale.
- Models and downloaded engines: `%LOCALAPPDATA%\Jarvis\models`. A speech
  fallback note from the host, `speech-fallback.txt`, is written there and
  shown in Settings → Brain → Listening.

On first start with no `%APPDATA%\Jarvis\settings.json`, the settings screen
creates the defaults and opens the setup dialog (LFM 3 1.7B or Gemma 4 12B,
engine/model download, Start Jarvis). Skip keeps the defaults and the dialog
does not open again. If the settings program cannot start (for example a
settings file from a newer version or a file it cannot write), a visible error
page opens in the default browser instead of failing silently with no window.

## Remove

```powershell
powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Jarvis\uninstall.ps1"
```

It removes all five programs (`jarvis-settings.exe`, `jarvis-settings-window.exe`,
`jarvis-host.exe`, `jarvis-pill-demo.exe`, `desktop-agent.exe`), the `voice`
  folder (workers and models), the readme and notices (including the voice
licences), the Start menu shortcut, `uninstall.ps1`, and the runtime
files (`voice-timers.json`, `echo-jobs.json`, `desktop-agent.json`,
`control-*.json`, `pill-events.jsonl` and `.1`, `engine.log` and `.1`,
`engine-<id>.log` and `.1`, `jarvis-window.log`, `settings.json.lock` and the
`echo` folder). It
keeps `settings.json` (with `settings.json.bak` and `settings.json.corrupt`
when present) and `llama-api-key.txt` in `%APPDATA%\Jarvis`, and models and
engines in `%LOCALAPPDATA%\Jarvis\models`.
Remove the
Jarvis Start-up entry with the Start-up switch in Settings before uninstalling,
or with `reg delete` later.

## What is checked and what still needs a real PC

The GitHub Actions `windows` job builds and runs the tests on `windows-latest`
for `jarvis-settings`, `jarvis-host`, `lyfe-voice`, `desktop-agent` and the
shared crates. It also checks that both settings programs have the GUI
subsystem, builds the native window and tray helper, runs the Start-up registry
entry and read-only settings checks, builds both voice workers with the static
C runtime, downloads the voice models with SHA-256 checks, checks the fetch
script's failure messages with local fixtures, and verifies the installer in a
folder with spaces (including the `voice` folder and voice licences, missing or
corrupt voice files, repeated install, repair and repeated uninstall with
runtime files removed and settings, API key, models and engines kept). The Linux
job installs WebKitGTK development files, builds and tests the native window
helper, tests the browser fallback line, and runs the Linux uninstall cleanup
test. The release workflow builds both zips and checks both GUI subsystems
again.

Not yet tested by a person on a Windows desktop: the actual WebView2 window,
tray menu clicks, hiding to the tray, the Start-up entry after sign-in, the
Echo pill's click-through margins and buttons, multi-monitor and DPI changes
while the pill is visible, and second launches of Jarvis Settings and the
Echo agent. Those need a look on Nate's PC; see
[TESTING-WINDOWS.md](TESTING-WINDOWS.md).

Not yet tested on real Windows hardware: a real microphone and speaker, a real
GPU with Strata, and a real model download in the settings dialog. Those need
a run on Nate's PC.
