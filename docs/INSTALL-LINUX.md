# Install Jarvis on Linux

## Install

From a release zip (the built programs are beside the script):

```sh
bash ./install.sh
```

From a source checkout it builds the programs first, so it needs Rust 1.85 or newer. If Rust is missing, the script prints the exact install command:
`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y`. You also need a C compiler and `pkg-config` (`build-essential pkg-config` on Debian/Ubuntu). To build the native window helper, install WebKitGTK and GTK 3 development files too (`libwebkit2gtk-4.1-dev libgtk-3-dev` on Debian/Ubuntu); without them `install.sh` skips the helper and the settings screen opens in the browser.

## Start

```sh
~/.local/bin/jarvis-settings
```

That opens the settings screen and Monitor in a native window using WebKitGTK, with the same LyfeOS look as the page. If WebKitGTK is missing, it prints one line that says so and opens the page in your browser instead. Add `--open` to open the page in your browser directly for debugging. The **Jarvis Settings** desktop entry does the same from the applications menu. `~/.local/bin/jarvis-host` is the host (for example `jarvis-host mic-test`). Run `./install.sh` again after an update; it is safe to run twice.

The tray icon is Windows-first; on Linux the app has no tray icon and closing the window stops running engines and exits.

## Where things live

- Binaries: `~/.local/bin/jarvis-settings`, `~/.local/bin/jarvis-settings-window`, `~/.local/bin/jarvis-host`, `~/.local/bin/jarvis-pill-demo`, `~/.local/bin/desktop-agent`.
- Readme and notices (when installed from the release zip): `~/.local/share/Jarvis/docs`.
- Desktop entry: `~/.local/share/applications/jarvis.desktop` (or `$XDG_DATA_HOME/applications/jarvis.desktop`).
- Autostart entry (when the Start-up switch is on): `~/.config/autostart/jarvis-settings.desktop` (or `$XDG_CONFIG_HOME/autostart/jarvis-settings.desktop`).
- Settings: `~/.config/Jarvis/settings.json` (or `$XDG_CONFIG_HOME/Jarvis/settings.json`).
- API key and engine logs: next to the settings file (`llama-api-key.txt`, `engine.log`, `engine-<id>.log`).
- Runtime files next to settings: `voice-timers.json`, `echo-jobs.json`, optional `desktop-agent.json`, `control-*.json` while the agent runs, `pill-events.jsonl`, and the `echo` folder (history and macros). Logs and the API key (`engine.log`, `engine-<id>.log`, `llama-api-key.txt`) live there too. `settings.json.lock` is a temporary lock file beside settings; an empty one left behind is stale.
- Models and downloaded engines: `~/.local/share/Jarvis/models` (or `$XDG_DATA_HOME/Jarvis/models`); engines go under `models/engines/<id>/<version>/`.
- Build cache: `~/.cache/jarvis/build` (or set `CARGO_TARGET_DIR` before running the installer).

## Remove

```sh
./uninstall.sh
```

It removes all five binaries (including `desktop-agent`), `jarvis.desktop`, the installed notices in `~/.local/share/Jarvis/docs`, the runtime files (`voice-timers.json`, `echo-jobs.json`, `desktop-agent.json`, `control-*.json`, `pill-events.jsonl`, `engine.log`, a stale `settings.json.lock`, `echo/`) and the default build cache. It leaves `settings.json`, `llama-api-key.txt`, models and engines in place, and is safe to run twice. Turn the Start-up switch off before uninstalling to remove the autostart entry. The old LyfeOS settings file is only ever read, never written.

## What works on Linux

- The settings screen with the live Monitor: RAM from `/proc/meminfo`; VRAM from AMD/Intel sysfs or NVIDIA `nvidia-smi`; power from `nvidia-smi` or hwmon; context tokens from llama.cpp, and model/endpoint info from Strata and Magnitude.
- Engine downloads, Start/Stop and logs for llama.cpp, Strata and Magnitude (headless on loopback). Unsloth Studio is store-only.
- Model downloads with size/SHA-256 checks, resume and cancel; the Model checker scan/import; model removal (a model in use by a running engine is refused).
- `jarvis-host run --enabled` console mode (no workers, microphone or ALSA needed): type Core commands, answers print as `Jarvis: ...`, and timers, game mode and quiet hours work. `jarvis-host mic-test`, the voice bridge library and test worker, and `jarvis-pill-demo` pill states in the terminal.
- `desktop-agent serve` builds on Linux and uses the shared Jarvis settings brain and engine; turn on Settings -> Echo first (off by default).

## Notes

- Strata's downloaded package is the control (headless) bundle; it does not include Strata's GPU engine. With the engine installed and a Strata run config it starts normally. On a PC without that engine, Strata's built-in scripted engine can be selected for a smoke test with `POST /api/engines/strata/settings` and `{"port":8080,"profile":"/path/to/run.json","engine":"mock"}`; the run config needs `exe`, `tokenizer` and `args` fields. The Monitor then reads the model id and context limit that Strata reports.
- Magnitude installs its own inference engine on its first `serve` start (about 336 MB) and answers on loopback.
- First run with no settings file opens the setup screen (LFM 3 1.7B or Gemma 4 12B, engine and model download, Start Jarvis); Skip keeps defaults and the flow does not open again. Echo has an off-by-default switch in the same settings file and uses the saved brain and engine.
- The default Linux host build is console-only and needs no audio library. `--features native-audio` builds and links when the ALSA development headers and library are available; on a machine without root they can be downloaded as `.deb` files and extracted. Capture was tested on Linux through a virtual ALSA device (the sandbox had no `/dev/snd`) and through the real TinyASR + llama.cpp + eSpeak voice bridge; a real microphone/speaker still needs a test on a PC with audio hardware.
- Strata's GPU engine was not available on the CPU-only test machine (`strata update --check`: no engine for this PC, needs `cpu`). The mock engine starts and is read by the Monitor (model and context limit only, no current context use).

## Windows-only for now

- The floating pill overlay window (the Linux demo prints states only).
- Global push-to-talk hotkey and live focus/activity policies.
- Game detection, Resource Engine sensors and Session.
- Windows performance-mode switching, sound/media/lock/sleep and app launching through the Desktop Agent.
- Windows per-process GPU memory counters; Linux reports system-wide VRAM from the driver instead.
- Live microphone/speaker capture with a real audio device, and Strata's GPU engine with a real GGUF, still need a test on the owner's PC.
