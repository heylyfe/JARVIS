# Jarvis on Linux

For the quick install script, desktop entry and removal, see [INSTALL-LINUX.md](INSTALL-LINUX.md).

Jarvis runs headless on Linux: the settings screen (with the live Monitor and engine Start/Stop), the host in console mode, the voice bridge library and a console pill demo. No engine window and no Strata window are opened. Nothing here touches LyfeOS files.

## Install Rust

You need Rust 1.85 or newer. With rustup:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"
```

You also need a C compiler and `pkg-config` (`build-essential pkg-config` on Debian/Ubuntu). The settings screen has no other system package need.

Each app is its own crate. Build from its folder:

```sh
cd jarvis/apps/jarvis-settings && cargo build --locked
cd jarvis/apps/jarvis-host && cargo build --locked
cd jarvis/apps/jarvis-pill && cargo build --locked
cd jarvis/apps/jarvis-voice-bridge && cargo build --locked
```

To keep the build folder small: `CARGO_TARGET_DIR=/tmp/target cargo build --locked`, then remove `/tmp/target`.

## Where files live

- Settings: `$XDG_CONFIG_HOME/Jarvis/settings.json`, or `~/.config/Jarvis/settings.json`.
- API key and engine logs: next to the settings file (`llama-api-key.txt`, `engine.log`, `engine-<id>.log`).
- Models and downloaded engines: `$XDG_DATA_HOME/Jarvis/models`, or `~/.local/share/Jarvis/models`. Engines go in `models/engines/<id>/<version>/`.
- On first run with no Jarvis settings file, the settings screen opens a short setup flow: pick LFM 3 1.7B (small default) or Gemma 4 12B (bigger), with size and RAM/VRAM; it downloads llama.cpp if missing and the model, then the Done screen starts Jarvis. Skip keeps the defaults and the flow does not open again. Everything is saved in the Jarvis settings file.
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

The host reads the same Jarvis settings file. Without `--llama-*` flags it starts llama.cpp with the model and engine saved in Settings. Live mode (`run --enabled`) needs the TinyASR and eSpeak worker paths on every OS. On Linux it also needs `--features native-audio` for a microphone; without it, the host exits with that message. On Linux the Windows app shortcuts (Notepad, Snipping Tool, ...) are skipped, so live voice still starts with Core commands, Echo tasks and answers.

## Engines that work on Linux

- **llama.cpp**: download from the Engines card (Linux x64 asset), then Start/Stop and log work. Start is headless on `127.0.0.1`, no web UI. Use the Monitor context tile for its live token use.
- **Strata** and **Magnitude**: store, Start/Stop and log use the same headless process control when their Linux assets are installed. Strata needs a saved Strata run config (`strata serve --profile`); the downloaded Strata control bundle does not include its GPU engine, so without that engine you can set `strata.engine` to `"mock"` through `/api/engines/strata/settings` for a scripted smoke test. Magnitude runs `magnitude serve` and installs its inference engine on first start.
- **Unsloth Studio**: store-only on every OS. It is never started or opened.

The Monitor reads RAM from `/proc/meminfo`, AMD (`amdgpu`) VRAM used and total from `/sys/class/drm/card*/device/mem_info_vram_used` and `mem_info_vram_total`, Intel when the driver reports the same files, NVIDIA with `nvidia-smi`, and power from `nvidia-smi` or hwmon `power1_average`. Anything a machine does not report shows "Not reported" with the reason.

## What does not work yet on Linux

- Real microphone and speaker capture: `native-audio` builds and links when ALSA development headers and the library are available (they can be extracted from `.deb` files without root). The Linux build was tested without hardware (`/dev/snd` missing): a 16 kHz speech clip was played through a virtual ALSA capture device (FIFO + file plugin) on the same cpal capture path, and the live host reached Thinking/Speaking/Done. The voice bridge end-to-end run used real TinyASR, real llama.cpp with Qwen3 0.6B and real eSpeak NG. A real microphone and speaker still need a test on a PC with audio hardware.
- The floating pill window: `jarvis-pill-demo` prints pill states in the terminal, and `--frames DIR` writes frames; the topmost overlay is Windows-only.
- Global push-to-talk hotkey: the console Enter key toggles push-to-talk instead.
- Game detection and Session: the Resource Engine sensors and Session are Windows-only; the host runs without them.
- Performance-mode switching of Windows animations and power plans is Windows-only (the mode value itself is saved in the Jarvis settings file).
- Desktop Agent voice tasks, sound control, media control, lock/sleep and app launching are Windows-only or gated.
- The Linux GPU readers were tested with fake sysfs trees here; real hardware values still need a check on the target PC.
- Strata GPU engine: on a CPU-only test machine (no `/dev/dri`, no NVIDIA devices) `strata update --check` reports that the feed has no engine for this PC and that it needs `cpu`; only CUDA/HIP/SYCL Linux engines are in the feed. `strata serve --engine mock` starts and answers, and the Monitor reads the model and 32768-token context limit from its `/v1/models`, but Strata does not report current context use and the mock engine is scripted (it does not load a GGUF). Strata also did not recognise the Qwen3 0.6B GGUF. Real Strata with a GPU engine and a real GGUF still needs the owner's PC.

## Run check

```sh
cd jarvis/apps/jarvis-settings
cargo test --locked --test linux_smoke
```

This starts the real settings screen on a temporary file, calls the Monitor and Settings routes, checks the answers and the saved file, then stops it and checks the port is closed.
