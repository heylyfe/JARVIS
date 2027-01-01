# JARVIS + Echo

Jarvis is a local voice assistant for Windows and Linux. The Jarvis Settings
screen finds and downloads a local engine (llama.cpp, Strata or Magnitude) and
a model, starts the engine headless, and shows live Monitor values. The Jarvis
host (`jarvis-host`) runs the wake pill, timers and reminders, quick spoken
answers (GPU use, game mode, weather on Windows) and Echo control. Nothing is
sent to a cloud service.

Current release: **Jarvis v0.3.13**. See [the v0.3.13 release notes](docs/RELEASE-NOTES-v0.3.13.md)
for what changed. Both release zips carry the voice workers (TinyASR, eSpeak NG
and the transcribe.cpp worker) and the English TinyASR and two Silero VAD models
in `voice/`, with pinned sizes and SHA-256 checks. Choose the speech-to-text
engine in **Settings → Brain → Listening**: Cohere Transcribe 2 Nano is the
default and is downloaded there (about 528 MB); Cohere Transcribe 2,
Qwen3-ASR 1.7B, Parakeet Ultra (English only) and TinyASR are the other choices.
If a chosen model or worker is missing or broken, JARVIS listens with TinyASR
and says so in Settings and in the log.

Echo is a desktop agent from [deegolol/echo](https://github.com/deegolol/echo)
(MIT licence) that shares Jarvis's settings, brain model and engine. Echo is
**off by default** and does nothing until you turn it on in **Settings → Echo**.
Echo has task history, macros, long-job cards with "Undo last action", and a
panic key that freezes its mouse and keyboard actions. It opens, clicks and
types on Windows, and on Linux with KDE Plasma or an X11 desktop such as XFCE
(see [docs/LINUX.md](docs/LINUX.md#echo-and-the-bigger-brain)). Media control
and lock/sleep are Windows-only.

Settings → About shows the app **Version**, the **Release** it came from (for
example `v0.3.13`, or `local build (not from a release)`), the source commit,
and the exact settings file and models folder in use.

## Install

Ready-built Windows and Linux zips are on
[GitHub Releases](https://github.com/heylyfe/JARVIS/releases). Each zip has the
programs, `install`/`uninstall` scripts, notices and a short README.

### Windows

In PowerShell, in the extracted zip folder:

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
& "$env:LOCALAPPDATA\Jarvis\jarvis-settings.exe"
```

`install.ps1` copies the programs to `%LOCALAPPDATA%\Jarvis` and adds **Jarvis
Settings** to the Start menu. In Settings, the first-run setup asks for an
engine, a model and a quant, downloads what is missing and starts the engine.
Start the voice host with the included voice files (the Windows release zip
carries the TinyASR, eSpeak NG and transcribe.cpp workers and the TinyASR and
Silero models in `voice\`; `install.ps1` copies them to `%LOCALAPPDATA%\Jarvis\voice`):

```powershell
$J = "$env:LOCALAPPDATA\Jarvis"
& "$J\jarvis-host.exe" run --enabled `
  --tinyasr-worker "$J\voice\tinyasr-worker.exe" `
  --tinyasr-model "$J\voice\en-ru-uk.tzf" `
  --tinyasr-vad "$J\voice\silero_vad.onnx" `
  --espeak-worker "$J\voice\espeak-ng-worker.exe"
```

Those `--tinyasr-*` flags force TinyASR and override the speech model saved
in Settings. Without them, `jarvis-host.exe run --enabled` finds the voice files
in `%LOCALAPPDATA%\Jarvis\voice\` and uses the speech model picked in
**Settings → Brain → Listening**. Cohere Transcribe 2 Nano (the default) listens
in English and French; Cohere Transcribe 2 and Qwen3-ASR 1.7B also listen in
French; Parakeet Ultra is English only because it cannot be told which language
to expect. French speech works with eSpeak NG in all cases. TinyASR listening
in French needs the optional `fr-de.tzf` pack and `--tinyasr-french-model`
(not in the zip). The workers and TinyASR model are GPL-3.0-or-later; Silero
VAD is MIT; the speech models are Apache-2.0 or CC-BY-4.0 and transcribe.cpp is
MIT (see `THIRD_PARTY.md`, `SBOM.md`, `TINYASR-LICENSE`, `ESPEAK-NG-LICENSE`,
`SILERO-VAD-LICENSE`, `APACHE-2.0-LICENSE`, `CC-BY-4.0-LICENSE` and
`TRANSCRIBE-CPP-LICENSE`). See [docs/TESTING-WINDOWS.md](docs/TESTING-WINDOWS.md)
for the checklist and [docs/JARVIS-VOICE-WINDOWS.md](docs/JARVIS-VOICE-WINDOWS.md)
for model hashes. Select **Start engine** in Settings or the tray, and turn on
**Settings → Echo** before running:

```powershell
& "$env:LOCALAPPDATA\Jarvis\desktop-agent.exe" serve
```

Settings are in `%APPDATA%\Jarvis`; models and engines are in
`%LOCALAPPDATA%\Jarvis\models`. To remove the programs while keeping settings
and models:

```powershell
powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Jarvis\uninstall.ps1"
```

### Linux

In a terminal, in the extracted zip folder:

```bash
bash ./install.sh
"$HOME/.local/bin/jarvis-settings"
```

`install.sh` copies the programs to `~/.local/bin` and adds **Jarvis
Settings** to the applications menu. Closing the native settings window stops
running engines. In browser mode (`--open` or the fallback), Ctrl+C or a plain
`kill` stops the settings server and any engine it started. In Settings, the first-run setup asks for an engine
(Linux x64 llama.cpp works on CPU), a model and a quant, downloads them with
size and SHA-256 checks, and starts the engine. `install.sh` checks the six
`voice/` files (sizes and SHA-256 for the three models) before copying anything,
installs them to `~/.local/bin/voice`, and repairs a damaged installed copy on
a repeat run. The Linux release host uses the real microphone and speaker
through ALSA (native audio); it needs the ALSA runtime library
`libasound.so.2` (Debian/Ubuntu `libasound2t64`, older releases `libasound2`):

```bash
"$HOME/.local/bin/jarvis-host" run --enabled
```

The host finds the voice workers and models in `~/.local/bin/voice` itself and
uses the speech model picked in **Settings → Brain → Listening**. Push-to-talk is
on by default: press Enter in the host console to start listening, speak, and
press Enter again to stop. You can also type commands at the prompt. For wake
word mode, pass one or more reference WAV clips of the wake word (0.2 to 3 s):

```bash
"$HOME/.local/bin/jarvis-host" run --enabled --wake-ref /path/to/jarvis.wav
```

A wake-word clip fires when its template score is at least 0.95. The host
compares the microphone against the reference clip; other speech must score
below 0.95. The launcher prints the package install hint if `libasound` is missing, and
the host stops with a plain message and fix hint if no microphone or speaker
is found (check `arecord -l` / `aplay -l` and `alsamixer`). If the microphone is lost or the default input changes while listening, the host prints one plain error and keeps retrying until the device is back. The wake pill
overlay and global hotkeys are Windows-only on Linux; pill states and the
microphone level print in the terminal. Echo stays off until turned on in
**Settings → Echo**; then start it with:

```bash
"$HOME/.local/bin/desktop-agent" echo
```

Settings are in `~/.config/Jarvis` (or `$XDG_CONFIG_HOME/Jarvis`); models and
engines default to `~/.local/share/Jarvis/models` (or
`$XDG_DATA_HOME/Jarvis/models`). Settings → About shows the exact paths. To
remove the programs while keeping settings and models:

```bash
bash ./uninstall.sh
```

`uninstall.sh` also removes the voice folder, the `jarvis-host` launcher and
`.bin`, notices, and runtime files such as timers, Echo job cards,
`pill-events.jsonl` and its `.1` backup, `engine.log`, `engine-<id>.log` and
their `.1` backups, `jarvis-window.log`, and a stale `settings.json.lock`,
while keeping
`settings.json` (and its `.bak` and `.corrupt` backups), `llama-api-key.txt`,
models, engines and any partial downloads. A `settings.json.lock` still held by a running host or settings
server is kept; locked files are named with a close-JARVIS retry hint while
the rest is removed.

## Voice phrases

These are real phrases handled by `jarvis-host` (say them on Windows or Linux
with the voice host, or type them in the host console):

- **Timers and reminders:**
  - "set a timer for 20 minutes"
  - "set a timer for an hour and a half"
  - "set a timer for half an hour"
  - "remind me at 4 to call mum"
  - "remind me at 4:30 pm to call mum"
  - "remind me at 16:00 to call mum"
  - "cancel the timer" / "cancel all"

  A finished timer says "Timer finished."; a reminder says "Reminder: call
  mum." Timers are saved in `voice-timers.json`, survive a host restart, and
  stay silent in quiet hours while the pill still shows "Timer finished".
- **GPU and memory:**
  - "what's eating my GPU?"
  - "what is using my graphics card?"
  - "how much VRAM is used?"

  Answers come from the live Monitor snapshot. Unknown values are spoken as
  "not reported", never guessed.
- **Game mode:**
  - "game mode on" (also "turn game mode on", "start game mode")
  - "game mode off" (also "turn game mode off", "stop game mode")

  Game mode waits while Echo is working. On unloads the model, stops the
  managed engine and pauses Echo; off starts the engine with saved settings
  and resumes Echo. If the engine will not start, game mode stays on. A command
  sent while the engine is starting or stopping waits briefly; if it is still
  not ready, Jarvis says plainly that the engine is starting instead of
  showing an HTTP 503 error.
- **Any question** goes to the local model, for example "what is 2 plus 2".
- **Echo:** turn Echo on in Settings → Echo, pick a main brain and download
  its model, then start `desktop-agent serve` (`desktop-agent echo` on Linux, for KDE
  and X11 desktops). Echo opens installed apps
  (from the Windows Start menu), known folders, websites, folder paths and
  document paths. Long Echo jobs leave a card in **Settings → Echo → Recent
  long Echo jobs**; "Undo last action" takes back only the last action.

## Keys

- **Push-to-talk:** `Ctrl+Alt+J` by default (Windows global hotkey; change
  `jarvis.host.push_to_talk_hotkey` in the settings file or Settings if you use
  another key). On Linux, push-to-talk is Enter in the host console (global
  hotkeys are Windows-only), or type a command and press Enter.
- **Echo panic key:** `Ctrl+Alt+Shift+E`. Stops Echo mouse and keyboard actions
  at once. It does not close apps or undo clicks already done; pressing it
  twice is safe. With no Echo session it says there is nothing to freeze.
- **API key:** no cloud key is needed. Jarvis creates a local random key for
  its own llama.cpp server in `llama-api-key.txt` beside `settings.json`, and
  the desktop agent reads it automatically when it uses Jarvis settings.
  `LLAMA_API_KEY` overrides that file. Put real cloud keys in environment
  variables, never in Git.

## Troubleshooting

### "Engine will not start"

Open **Settings → Engines** and read the engine error and its log, or the log
file beside `settings.json` (`engine.log`, `engine-<id>.log`). Common reasons
the log makes clear:

- The engine or model is not downloaded yet. Run setup again, or use the
  download button on the engine and model cards.
- The model file is missing, incomplete or in a different folder. Check
  **Settings → Models folder** and the Model checker.
- The port is already in use. Change the engine port in **Settings → Engine
  settings**, or stop the other program using it.
- Game mode is on. It deliberately stops the managed engine; say or type
  "game mode off" to start it again.
- No usable GPU or unsupported driver. Set **GPU layers** to `0` for CPU in
  Engine settings, then Start engine. Linux needs the engine downloaded for
  Linux x64; macOS is not supported.

### "No VRAM numbers"

Monitor shows **Not reported** with a reason instead of a guess. VRAM is only
reported when the OS or driver gives it:

- **Windows:** needs a working GPU driver and DXGI/PDH performance counters.
  Update the graphics driver. Some virtual machines, remote sessions and
  containers do not expose VRAM or power; integrated GPUs may report no
  dedicated VRAM. Power needs `nvidia-smi` or a supported driver.
- **Linux:** NVIDIA needs `nvidia-smi`; AMD/Intel need the driver's sysfs
  `mem_info_vram_used` / `mem_info_vram_total`. Power needs `nvidia-smi` or
  hwmon. Without one of these readers, the tile stays "Not reported".
- RAM, context left and loaded model are separate tiles and still work when
  VRAM is not reported.

### "No microphone"

- **Windows:** check **Windows Settings → Privacy & security → Microphone**
  allows desktop apps, and choose the right input device in Sound settings.
  `jarvis-host.exe mic-test` runs a scripted fake-audio check, not your real
  microphone. For live voice, run `jarvis-host.exe run --enabled` with the
  TinyASR/eSpeak worker and model paths described above in **Install →
  Windows**. If the host cannot open the microphone or its voice workers, it
  prints the reason on the console (worker errors are inherited there).
- **Linux:** the release zip ships the workers, English model and Silero VAD
  in `voice/`, and `install.sh` copies them to `~/.local/bin/voice`. Run
  `~/.local/bin/jarvis-host run --enabled`: the host stops with a plain message
  and fix hint when no microphone or speaker is found. Check `arecord -l`,
  `aplay -l` and `alsamixer`, and make sure the ALSA runtime library
  (`libasound.so.2`) is installed; the launcher prints the package name if it
  is missing. A source build needs `libasound2-dev` (or your distribution's
  ALSA development package) for native audio; see [docs/LINUX.md](docs/LINUX.md).
- Make sure no other program has exclusive use of the microphone and that the
  input is not muted in the OS mixer.

## Build from source

Each app is a standalone crate (there is no root workspace `Cargo.toml`). With
Rust 1.85 or newer, build from a crate folder:

```sh
cd jarvis/apps/jarvis-settings && cargo build --locked
cd jarvis/apps/jarvis-host && cargo build --locked
cd echo/apps/desktop-agent && cargo build --locked
```

On Linux, install `build-essential pkg-config`; `jarvis-window` needs
`libwebkit2gtk-4.1-dev libgtk-3-dev libx11-dev`; `voice-transcribe` (the
`transcribe-worker` program) needs CMake and a C++ compiler; native audio needs
`libasound2-dev`. Build the Linux host with
`cargo build --release --locked --features native-audio` (or run `install.sh`,
which does this when the ALSA development files are present) and build the
voice workers from `jarvis/services/voice-tinyasr`,
`jarvis/services/voice-espeak` and `jarvis/services/voice-transcribe`. The
Windows host and worker use the Win32 APIs and the static C runtime in the
release build; the transcribe worker needs CMake and the MSVC C++ compiler. Tests and cross-platform notes are
in [docs/](docs/) (start with [docs/INSTALL-WINDOWS.md](docs/INSTALL-WINDOWS.md)
and [docs/LINUX.md](docs/LINUX.md)).

## Licences and credits

Echo crates come from [deegolol/echo](https://github.com/deegolol/echo) at
pinned revision `7b57c7d4aa9463981968cca895da0ef5b35f9e6d`, under the MIT
licence; `echo/third_party/echo-gate` is vendored from the same revision. See
`echo/ECHO-LICENSE`, `echo/third_party/echo-gate/LICENSE`,
`docs/THIRD_PARTY.md` and `docs/SBOM.md`. Jarvis and LyfeOS crates keep their own
licence metadata and notices; no new licence is granted for crates marked
`UNLICENSED`. The speech models keep their own licences: Apache-2.0 for Cohere
and Qwen, CC-BY-4.0 for Parakeet Ultra, GPL-3.0-or-later for TinyASR, and MIT
for Silero VAD and transcribe.cpp. Speech models are not stored in Git.
