# Install Jarvis on Linux

## Install

From a release zip (the built programs, `install.sh`, `uninstall.sh` and the `voice` folder are beside each other):

```sh
bash ./install.sh
```

The release zip carries the native-audio host, the TinyASR, eSpeak and transcribe.cpp workers, and `voice/en-ru-uk.tzf`, `voice/silero_vad.onnx` and `voice/silero-vad-v6.2-F32.gguf`. `install.sh` checks the three models by size and SHA-256 and checks the three workers are present and non-empty before it copies anything. The French TinyASR model `fr-de.tzf` is not in the zip; the default speech model Cohere Transcribe 2 Nano is downloaded in Settings → Brain → Listening.

From a source checkout it builds the programs first, so it needs Rust 1.85 or newer. If Rust is missing, the script prints the exact install command:
`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y`. You also need a C compiler and `pkg-config` (`build-essential pkg-config` on Debian/Ubuntu), and CMake plus a C++ compiler to build `transcribe-worker` (`cmake` and `g++` on Debian/Ubuntu). Install ALSA development files (`libasound2-dev` on Debian/Ubuntu, `alsa-lib-devel` on Fedora, `alsa-lib` on Arch) so the host is built with real microphone and speaker support; without them the script builds the console-only host. To build the native window helper, install WebKitGTK and GTK 3 development files too (`libwebkit2gtk-4.1-dev libgtk-3-dev` on Debian/Ubuntu); without them `install.sh` skips the helper and the settings screen opens in the browser.

On a machine running the release zip, the only audio package needed is the `libasound2` runtime library (`libasound2t64` on newer Debian/Ubuntu, `alsa-lib` on Fedora/Arch). If it is missing, `~/.local/bin/jarvis-host` stops at once and prints the install command for your distribution.

`install.sh` is safe to run again. It replaces damaged installed voice files, including a model whose size or SHA-256 is wrong. An incomplete or damaged release `voice` folder stops with one clear error before anything is copied.

## Start

```sh
~/.local/bin/jarvis-settings
```

That opens the settings screen and Monitor in a native window using WebKitGTK, with the same LyfeOS look as the page. If WebKitGTK is missing, it prints one line that says so and opens the page in your browser instead. Add `--open` to open the page in your browser directly for debugging. Closing the native window stops running engines. In browser mode (`--open` or the fallback), Ctrl+C or a plain `kill` stops the settings server and any engine it started. The **Jarvis Settings** desktop entry does the same from the applications menu. `~/.local/bin/jarvis-host` is the host (for example `jarvis-host mic-test`). Run `./install.sh` again after an update.

To use voice, start the host with its voice files found automatically in `~/.local/bin/voice`:

```sh
~/.local/bin/jarvis-host run --enabled
```

On Linux, Enter toggles push-to-talk in the console. Add `--wake-ref /path/to/jarvis.wav` to listen for a wake word instead. The host picks the speech worker from the model saved in **Settings → Brain → Listening** and uses the TinyASR, eSpeak and transcribe.cpp files in `~/.local/bin/voice` automatically. The explicit `--tinyasr-worker`, `--tinyasr-model`, `--tinyasr-vad` and `--espeak-worker` flags still work for source builds or other files, and passing any `--tinyasr-*` flag forces TinyASR. `jarvis-host.bin` is the real native-audio program and `jarvis-host` is the launcher that checks for `libasound`.

The tray icon is Windows-first; on Linux the app has no tray icon and closing the window stops running engines and exits.

## Where things live

- Binaries: `~/.local/bin/jarvis-settings`, `~/.local/bin/jarvis-settings-window`, `~/.local/bin/jarvis-host` (launcher), `~/.local/bin/jarvis-host.bin` (native-audio program), `~/.local/bin/jarvis-pill-demo`, `~/.local/bin/desktop-agent`.
- Voice files: `~/.local/bin/voice/tinyasr-worker`, `espeak-ng-worker`, `transcribe-worker`, `en-ru-uk.tzf`, `silero_vad.onnx`, `silero-vad-v6.2-F32.gguf`. Speech models downloaded in Settings go to `~/.local/share/Jarvis/models/speech` (or `$XDG_DATA_HOME/Jarvis/models/speech`). A fallback note from the host is written to `speech-fallback.txt` in the models folder.
- Readme and notices (when installed from the release zip): `~/.local/share/Jarvis/docs`.
- Desktop entry: `~/.local/share/applications/jarvis.desktop` (or `$XDG_DATA_HOME/applications/jarvis.desktop`).
- Autostart entry (when the Start-up switch is on): `~/.config/autostart/jarvis-settings.desktop` (or `$XDG_CONFIG_HOME/autostart/jarvis-settings.desktop`).
- Settings: `~/.config/Jarvis/settings.json` (or `$XDG_CONFIG_HOME/Jarvis/settings.json`).
- API key and engine logs: next to the settings file (`llama-api-key.txt`, `engine.log`, `engine-<id>.log`). Rotated logs keep one `.1` backup.
- Runtime files next to settings: `voice-timers.json`, `echo-jobs.json`, optional `desktop-agent.json`, `control-*.json` while the agent runs, `pill-events.jsonl` (with `pill-events.jsonl.1` after rotation), and the `echo` folder (history and macros). Logs and the API key (`engine.log`, `engine-<id>.log`, `jarvis-window.log`, `llama-api-key.txt`) live there too. `settings.json.lock` is a temporary lock file beside settings; an empty one left behind is stale.
- Models and downloaded engines: `~/.local/share/Jarvis/models` (or `$XDG_DATA_HOME/Jarvis/models`); engines go under `models/engines/<id>/<version>/`. Partial downloads under `models/downloads` are kept by uninstall.
- Build cache: `~/.cache/jarvis/build` (or set `CARGO_TARGET_DIR` before running the installer).

## Remove

```sh
./uninstall.sh
```

It removes all programs (including `jarvis-host.bin` and the `jarvis-host` launcher), the whole `voice` folder, `jarvis.desktop`, the installed notices in `~/.local/share/Jarvis/docs`, the runtime files (`voice-timers.json`, `echo-jobs.json`, `desktop-agent.json`, `control-*.json`, `pill-events.jsonl` and `.1`, `engine.log`, `engine.log.1`, `engine-<id>.log` and `.1`, `jarvis-window.log`, a stale `settings.json.lock`, `echo/`) and the default build cache. It leaves `settings.json` (with `settings.json.bak` and `settings.json.corrupt` when present), `llama-api-key.txt`, models, engines and any model download in progress in place. If the host is still running, or a file is locked, it removes what it can, names the locked items, keeps a `settings.json.lock` that is still held, exits with an error and asks you to close JARVIS and run it again. Running it twice is safe. Turn the Start-up switch off before uninstalling to remove the autostart entry. The old LyfeOS settings file is only ever read, never written.

`install.sh` and `uninstall.sh` were checked from a staged release folder whose path and home contain spaces and non-ASCII letters, with a running host, a held lock, a model download in progress, a read-only program folder, an incomplete or damaged voice folder, a repeat install that repairs a damaged model, and a repeat uninstall.

## What works on Linux (v0.3.13)

- The settings screen with the live Monitor: RAM from `/proc/meminfo`; VRAM from AMD/Intel sysfs or NVIDIA `nvidia-smi`; power from `nvidia-smi` or hwmon; context tokens from llama.cpp, and model/endpoint info from Strata and Magnitude.
- Engine downloads, Start/Stop and logs for llama.cpp, Strata and Magnitude (headless on loopback). Unsloth Studio is store-only.
- Model downloads with size/SHA-256 checks, resume and cancel; the Model checker scan/import; model removal (a model in use by a running engine is refused).
- Native voice in `jarvis-host run --enabled`: real microphone capture and speaker playback through cpal/ALSA, push-to-talk with Enter, wake word with `--wake-ref`, timer speech, and the `what's eating my GPU?` answer. A missing microphone or speaker stops with a plain message and a fix hint; if the microphone is lost or the default input changes while listening, the host prints one plain `Microphone problem:` error and keeps retrying until the device is back; a missing `libasound` is named by the launcher with the package hint. When the engine is starting or shutting down the host waits a few seconds at most and then gives a plain notice, never raw HTTP JSON.
- `jarvis-host mic-test`, the voice bridge library and `jarvis-pill-demo` pill states in the terminal.
- `desktop-agent echo` clicks and types on KDE and X11 desktops, with the shared Jarvis brain and engine; turn on Settings -> Echo first (off by default). See [LINUX.md](LINUX.md#echo-and-the-bigger-brain).

## Tested here and still needing a real PC

The build sandbox had no `/dev/snd` and no system `libasound`. The real release files (TinyASR, eSpeak and Silero VAD with `en-ru-uk.tzf` and `silero_vad.onnx`) were tested through cpal on a virtual ALSA device (the ALSA `file` plugin with a real-time FIFO): live push-to-talk with a captured WAV, wake word with a captured "Jarvis" WAV, timer speech after a one-minute timer, and the spoken `what's eating my GPU?` answer typed into the host. `install.sh` and `uninstall.sh` passed the staged folder checks above.

Still needs the owner's Linux PC with real audio hardware: a physical microphone and speakers through ALSA, PipeWire or PulseAudio; the system `libasound` package and its launcher hint; human speech for "what's eating my GPU?" through the microphone (the synthetic eSpeak recording did not transcribe reliably); wake-word false accepts and misses with a real voice; and a real GPU reading for Strata. The Windows checks are in [TESTING-WINDOWS.md](TESTING-WINDOWS.md).

## Notes

- Strata's downloaded package is the control (headless) bundle; it does not include Strata's GPU engine. With the engine installed and a Strata run config it starts normally. On a PC without that engine, Strata's built-in scripted engine can be selected for a smoke test with `POST /api/engines/strata/settings` and `{"port":8080,"profile":"/path/to/run.json","engine":"mock"}`; the run config needs `exe`, `tokenizer` and `args` fields. The Monitor then reads the model id and context limit that Strata reports.
- Magnitude installs its own inference engine on its first `serve` start (about 336 MB) and answers on loopback.
- First run with no settings file opens the setup screen (LFM 3 1.7B or Gemma 4 12B, engine and model download, Start Jarvis); Skip keeps defaults and the flow does not open again. Echo has an off-by-default switch in the same settings file and uses the saved brain and engine.
- Strata's GPU engine was not available on the CPU-only test machine (`strata update --check`: no engine for this PC, needs `cpu`). The mock engine starts and is read by the Monitor (model and context limit only, no current context use).

## Windows-only for now

- The floating pill overlay window (the Linux demo prints states only).
- Global push-to-talk hotkey and live focus/activity policies.
- Game detection, Resource Engine sensors and Session.
- Windows performance-mode switching, sound/media/lock/sleep and app launching through the Desktop Agent.
- Windows per-process GPU memory counters; Linux reports system-wide VRAM from the driver instead.
