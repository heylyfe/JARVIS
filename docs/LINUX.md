# Jarvis on Linux

For the install script, desktop entry and removal, see [INSTALL-LINUX.md](INSTALL-LINUX.md).

Jarvis v0.3.13 runs headless on Linux: the settings screen (with the live Monitor and engine Start/Stop), `jarvis-host` with a real microphone and speaker when audio hardware and `libasound` exist, the voice bridge library, the two GPL voice workers, and a console pill demo. No engine window and no Strata window are opened. Closing the native settings window stops running engines; in browser mode (`--open` or the WebKitGTK fallback), Ctrl+C or a plain `kill` stops the settings server and any engine it started. Nothing here touches LyfeOS files.

## Install Rust

You need Rust 1.85 or newer. With rustup:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"
```

You also need a C compiler and `pkg-config` (`build-essential pkg-config` on Debian/Ubuntu). For microphone and speaker support, install the ALSA development files too: `libasound2-dev` on Debian/Ubuntu, `alsa-lib-devel` on Fedora, or `alsa-lib` on Arch. Without them the host still builds as a console-only program. A release zip already contains the native-audio host, the workers and the models, so only the `libasound2` runtime library (or `alsa-lib`) is needed on the PC that runs it.

Each app is its own crate. Build from its folder:

```sh
cd jarvis/apps/jarvis-settings && cargo build --locked
cd jarvis/apps/jarvis-host && cargo build --locked                        # console-only host
cd jarvis/apps/jarvis-host && cargo build --locked --features native-audio # real microphone and speaker
cd jarvis/services/voice-tinyasr && cargo build --locked
cd jarvis/services/voice-espeak && cargo build --locked
cd jarvis/apps/jarvis-pill && cargo build --locked
cd jarvis/apps/jarvis-voice-bridge && cargo build --locked
```

To keep the build folder small: `CARGO_TARGET_DIR=/tmp/target cargo build --locked`, then remove `/tmp/target`.

## Where files live

- Settings: `$XDG_CONFIG_HOME/Jarvis/settings.json`, or `~/.config/Jarvis/settings.json`.
- API key and engine logs: next to the settings file (`llama-api-key.txt`, `engine.log`, `engine-<id>.log`). Engine logs rotate at 1 MB to a single `.1` file. `pill-events.jsonl` rotates at 64 KiB to `pill-events.jsonl.1`, so recent history stays but the files do not grow without limit.
- Settings backup: each successful save also writes `settings.json.bak`. If `settings.json` is corrupt or half-written, the last saved copy is restored automatically and the broken file is kept as `settings.json.corrupt`. A file with an unknown newer version is left unchanged and reported with a clear error.
- Models and downloaded engines: `$XDG_DATA_HOME/Jarvis/models`, or `~/.local/share/Jarvis/models`. Engines go in `models/engines/<id>/<version>/`.
- Installed voice files (release zip installs): `~/.local/bin/voice/` with `tinyasr-worker`, `espeak-ng-worker`, `transcribe-worker`, `en-ru-uk.tzf`, `silero_vad.onnx` and `silero-vad-v6.2-F32.gguf`. The French TinyASR model `fr-de.tzf` is not shipped. Speech models downloaded in **Settings → Brain → Listening** go to `models/speech/`; choose Cohere Transcribe 2 Nano (default), Cohere Transcribe 2, Qwen3-ASR 1.7B, Parakeet Ultra or TinyASR there. If a chosen model or worker is missing or broken, JARVIS listens with TinyASR and writes `speech-fallback.txt` in the models folder; Settings shows the note.
- On first run with no Jarvis settings file, the settings screen opens setup in three steps: 1) engine (llama.cpp, Strata or Magnitude, each with the real latest GitHub release size for this PC and what it needs), 2) model (LFM 3 1.7B, Gemma 4 12B or another listed brain), 3) quant (the real GGUF quants that model has, with file size, RAM/VRAM and SHA-256), then it downloads the chosen engine and quant if missing and the Done screen starts the chosen engine. The choices are saved as `active_engine`, `main_brain` and `main_quant` in the Jarvis settings file. Skip keeps the defaults and the flow does not open again.
- **Engine options** in Settings (context size, KV cache type `f16`/`q8_0`/`q4_0`, GPU layers Auto or 0 for CPU) are saved in the Jarvis settings file and applied when llama.cpp starts: `--ctx-size`, `--cache-type-k`/`--cache-type-v`, `--n-gpu-layers`. Strata and Magnitude do not support these options from Jarvis; their forms say so.
- **Pixel pet:** Settings has a Pixel pet section (on/off, pet choice with pixel previews, small/medium/large size). On Windows the pet sits at the left of the wake pill and is the tray icon. On Linux the setting is saved for `jarvis-host`, but the floating pill overlay and tray icon are Windows-only: on Linux `jarvis-pill-demo` and `jarvis-host` print pill states in the terminal (the pet drawing itself works in the pill library and console demo).
- The old LyfeOS settings file is read once, read-only, and its supported values are kept under `legacy_lyfeos`. The LyfeOS file is never written.
- Echo (`echo/apps/desktop-agent`) reads the Jarvis settings file for its brain and engine. The Echo switch in the settings screen is off by default (`echo.enabled: false`); turning it on needs a selected brain whose model file is present. On Linux the engine URL maps to `http://127.0.0.1:<engine.port>`.

## Start Jarvis

Settings screen (default `http://127.0.0.1:5199/`):

```sh
cd jarvis/apps/jarvis-settings
cargo run --locked -- --config ~/.config/Jarvis/settings.json
```

Host, off by default:

```sh
cd jarvis/apps/jarvis-host
cargo run --locked                      # prints usage, starts nothing
cargo run --locked -- mic-test          # scripted audio check, console pill states
```

The host reads the same Jarvis settings file. Without `--llama-*` flags it attaches to the engine saved in Settings. An installed native-audio host finds its voice workers and models in `voice/` beside the program (`~/.local/bin/voice/`) and chooses the speech worker from the saved `speech_model` setting, so no worker flags are needed; any `--tinyasr-*` flag forces TinyASR:

```sh
~/.local/bin/jarvis-host run --enabled
~/.local/bin/jarvis-host run --enabled --wake-ref ~/jarvis.wav
```

The four explicit flags still work and can point to other files: `--tinyasr-worker`, `--tinyasr-model`, `--tinyasr-vad`, `--espeak-worker`. Passing only some of them is an error. The `jarvis-host` file in the release zip is a small launcher; it checks for `libasound.so.2` and prints the install command for Debian/Ubuntu, Fedora or Arch when it is missing. The real program is `jarvis-host.bin`; `install.sh` installs both.

Press Enter in the console to toggle push-to-talk (the global hotkey is Windows-only). The terminal shows what the microphone heard (`You: ...`) and every answer (`Jarvis: ...`), also while quiet hours mute the voice. With `--wake-ref WAV` the host listens for the wake word instead. Linux has no Clock app, so timers, alarms and reminders ring from `jarvis-host` and only while it runs. Timer speech, timer commands and "what's eating my GPU?" work through the real audio path. If no microphone or no speaker is found, the host stops with a plain message and the `arecord -l` / `aplay -l` / `alsamixer` hint after logging the ALSA detail. If the engine is starting or stopping, the host waits a few seconds at most and then says the engine is starting; raw HTTP JSON is never shown. When a long conversation fills the 8192-token context, the host says so in plain words, clears the old turns, and the next question starts fresh. A message over the input limit gets a plain "too long" reply. A host built without `--features native-audio` still works in console mode: type Core commands and answers print in the terminal.

Another program can keep JARVIS running with no window: `jarvis-settings --background` serves only, and ends any engine it started when it gets SIGTERM. A normal launch then opens the window on that server, and closing the window stops nothing. Set `JARVIS_AUTOSTART_PROGRAM` to the program that "Start Jarvis with the desktop" should start instead of `jarvis-settings`.

## Remove

`uninstall.sh` removes the programs (including `jarvis-host.bin` and the launcher), the `voice` folder, the desktop entry, installed notices, stored runtime files (timers, Echo job cards, `pill-events.jsonl` and `.1`, `engine.log`, `engine.log.1`, `engine-<id>.log` and `.1`, `jarvis-window.log`, `control-*.json` and `echo/`) and the build cache. It keeps `settings.json` (with `settings.json.bak` and `settings.json.corrupt` when present), `llama-api-key.txt`, models, engines and any model download in progress. A `settings.json.lock` held by a running host is kept with a notice; a stale one is removed. Locked files are reported and the rest is still removed; run it again after closing JARVIS. Running it twice is safe. See [INSTALL-LINUX.md](INSTALL-LINUX.md).

## Engines that work on Linux

- **llama.cpp**: download from the Engines card (Linux x64 asset), then Start/Stop and log work. Start is headless on `127.0.0.1`, no web UI. Use the Monitor context tile for its live token use.
- **Strata** and **Magnitude**: store, Start/Stop and log use the same headless process control when their Linux assets are installed. Strata needs a saved Strata run config (`strata serve --profile`); the downloaded Strata control bundle does not include its GPU engine, so without that engine you can set `strata.engine` to `"mock"` through `/api/engines/strata/settings` for a scripted smoke test. Magnitude runs `magnitude serve` and installs its inference engine on first start.
- **Unsloth Studio**: store-only on every OS. It is never started or opened.

The Monitor reads RAM from `/proc/meminfo`, AMD (`amdgpu`) VRAM used and total from `/sys/class/drm/card*/device/mem_info_vram_used` and `mem_info_vram_total`, Intel when the driver reports the same files, NVIDIA with `nvidia-smi` (with two AMD GPUs, such as a Ryzen's built-in one beside a Radeon card, the one with the most memory is read), and power from `nvidia-smi` or hwmon `power1_average`. Anything a machine does not report shows "Not reported" with the reason.

## What was tested in this sandbox and what still needs a real PC

There was no `/dev/snd` and no system `libasound` in the build sandbox. Voice was tested with the real TinyASR, Silero VAD and eSpeak workers and the pinned model files through cpal on a virtual ALSA device (the ALSA `file` plugin with a real-time FIFO), not with audio hardware:

- Push-to-talk in the live host with a captured WAV saying "Set a timer for five minutes.": real TinyASR recognized it, the timer was saved in `voice-timers.json`, and the host spoke the reply through the cpal output path (captured non-silent audio).
- Wake word in the live host with a captured "Jarvis" WAV as `--wake-ref` and as the input: the listen window opened, the following timer phrase was recognized, saved and spoken.
- Timer speech: a typed one-minute timer fired after 60 seconds; the pill showed "Timer finished" and the host spoke "Timer finished." through the audio output path.
- "what's eating my GPU?" typed in the live host: the Monitor `not reported` answer was spoken through the audio output path. The synthetic eSpeak recording of that phrase did not transcribe reliably with TinyASR, so the microphone version of this question needs a human voice check.
- `install.sh` and `uninstall.sh` were tested from a staged release folder with spaces and non-ASCII letters in the path, including damaged voice files, repeat install, running host, held lock, model download in progress and locked files.

v0.3.5 was also checked live against a real llama.cpp engine and Qwen3 0.6B on a clean test home: an ordinary question gets a normal answer, not a tool confirmation; a full context gives a plain reply, clears the old turns, and the next question works; messages over the 8000-character pipeline limit and over Core's 4096-character limit get a plain "too long" reply; switching the main brain while the engine runs restarts llama.cpp on the new model, and a missing model is refused with a plain message; a wrong-size catalog model file is refused before start with its expected and found sizes; a corrupt or half-written settings file is restored from `settings.json.bak` with the broken copy kept as `.corrupt`, while an unknown newer version exits with a plain error and leaves the file unchanged; two settings launches at once leave one server running and the other exits cleanly with code 0; a disk-full model download keeps its partial file and retry resumes and verifies it, and a disk-full engine unpack removes the staging files and reports that the disk is full. The visible startup error page for Windows-only failures still needs the owner's Windows PC.

v0.3.6 was checked under a longer voice soak on the same virtual ALSA device, with the real voice workers and the real llama.cpp engine: about 57 minutes of push-to-talk (248 turns, including overlapping turns, barge-in, and long holds that filled the queue) and about 45 minutes of wake-word turns (235 turns; 157 of 157 positive clips detected, 0 false accepts in 78 negative probes). The host stayed up for both runs. When the host could not keep up it dropped old audio instead of failing; host RSS stayed around 10–15 MB and the engine stayed around 1.64 GB with no growth. The wake template threshold was raised from 0.85 to 0.95 because 0.85 accepted 11 of 24 synthetic distractor clips in the offline sweep; 0.95 accepted none and missed none of the 4 positive clips, and the wake soak had 0 misses. Echo was also run on Linux against the real llama.cpp engine and model with a headless Echo session: turning Echo on in `settings.json`, reading the local engine key without `LLAMA_API_KEY`, opening folders and document paths (including a `C:\\...` path), a screen question, Drive and voice-Drive Settings refusals, typing and undo, freeze/resume and panic stop all worked. The real Echo Windows client, UIA, desktop overlay, app launching and real audio hardware still need the owner's PC.

After v0.3.6, Echo's screen-task loop was fixed in the desktop agent: it now stops a repeated action (skipping to the next candidate, or ending with "I could not find a working way to do that"), stops a slow A-B-A-B loop, stops after three actions with no change to the screen or focused window and says what it tried, and limits a task to a configurable number of actions (`max_actions`, default 40, in `desktop-agent.json` or `DESKTOP_AGENT_MAX_ACTIONS`). Task updates also carry an `end_reason` (`repeated_action`, `slow_loop`, `no_progress`, `max_actions`, or the older `no_change`, `max_turns` and `time_limit`). Three plain key presses in a row (for example `press down` to move a list) are still allowed, and the small-model and full prompts now say not to repeat an action, to prefer an element not yet tried, and to use the finish step when the goal looks done. The desktop-agent session tests cover repeated actions with and without a next candidate, slow loops, three `press down`, a screen with no elements, a client disconnect mid-task, `freeze` during the guard, the no-progress stop, and the configurable limit.

With the real llama.cpp engine and Qwen3 0.6B in a headless Echo session, using the same headless client before and after (it now sends AX elements before frame meta so each turn sees the new screen):

| Task | v0.3.6 before | New agent after |
| --- | --- | --- |
| `click the file echo-readme.txt` | 1 action, completed | 1 action, completed |
| `click the Help button` | 4 actions, needs_input | 1 action, completed |
| `click the Echo Tests folder and open echo-demo.txt` | 4 actions, needs_input | 2 actions, completed |
| `click the Flush Cache button` (no such element) | 4 actions, needs_input | 3 actions, needs_input, `end_reason: no_progress`, plain reply says what it tried |

With the older soak order (frame meta before AX), v0.3.6 used 5 actions for the file click, 30 for Help, 5 for the two-click task and 4 for the impossible task, all ending `needs_input` with the old messages; the new agent stopped after 1, 1, 3 and 3 actions with `repeated_action`, `repeated_action`, `repeated_action` and `no_progress`.

Still needs a real Linux PC with audio hardware: real microphone capture and speaker playback through ALSA/PipeWire/PulseAudio, the system `libasound` package and missing-library message, a human saying "what's eating my GPU?" through the microphone, wake-word false accepts and misses with a real voice, and the `install.sh` source build with real ALSA headers. Windows runtime checks are in [TESTING-WINDOWS.md](TESTING-WINDOWS.md).

## Echo and the bigger brain

`desktop-agent echo` runs Echo on Linux: its brain (`serve`) and its hands on this desktop. It needs KDE Plasma, or any desktop on X11 such as XFCE. GNOME and other Wayland desktops are not supported and it says so.

- It reads names from the accessibility bus and clicks and types through KWin or X11. On KDE, the program must be installed with a desktop file that asks for `X-KDE-Wayland-Interfaces` and `X-KDE-DBUS-Restricted-Interfaces`; LyfeOS ships one (`org.lyfeos.echo.desktop`).
- It starts work only while the Echo switch is on. Events come out as JSON lines, for the pill of the desktop to show. Risky steps wait for `yes` or `no` on its input, and no answer is a no.
- Move the mouse to stop it. On X11, pressing Esc twice does too.
- Programs that do not say what is on their window (some Chromium and Electron ones) need a brain that sees pictures.

A bigger brain on llama.cpp runs beside the main one, on the next port (9932 when the main port is 9931). It loads only when Gemma is called or Echo plans a long job, so it uses no graphics memory before. Before 2026-12-31 both used the same port, and the small model answered in Gemma's name.

## What does not work yet on Linux

- The floating pill window: `jarvis-pill-demo` prints pill states in the terminal, and `--frames DIR` writes frames; the topmost overlay is Windows-only.
- Global push-to-talk hotkey: the console Enter key toggles push-to-talk instead.
- Game detection and Session: the Resource Engine sensors and Session are Windows-only; the host runs without them.
- Performance-mode switching of Windows animations and power plans is Windows-only (the mode value itself is saved in the Jarvis settings file).
- Sound control, media control and lock/sleep by voice are Windows-only. Echo works on Linux, see below; its drawing on the screen for guides is Windows-only.
- The Linux GPU readers were tested with fake sysfs trees here; real hardware values still need a check on the target PC.
- Strata GPU engine: on a CPU-only test machine (no `/dev/dri`, no NVIDIA devices) `strata update --check` reports that the feed has no engine for this PC and that it needs `cpu`; only CUDA/HIP/SYCL Linux engines are in the feed. `strata serve --engine mock` starts and answers, and the Monitor reads the model and 32768-token context limit from its `/v1/models`, but Strata does not report current context use and the mock engine is scripted (it does not load a GGUF). Strata also did not recognise the Qwen3 0.6B GGUF. Real Strata with a GPU engine and a real GGUF still needs the owner's PC.

## Run check

```sh
cd jarvis/apps/jarvis-settings
cargo test --locked --test linux_smoke
```

This starts the real settings screen on a temporary file, calls the Monitor and Settings routes, checks the answers and the saved file, then stops it and checks the port is closed.
