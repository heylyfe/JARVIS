# JARVIS + Echo

This repo holds two related projects from LyfeOS in one place:

- **JARVIS**: the LyfeOS voice assistant. It has the `jarvis-core` brain, the
  host, the wake pill, the voice bridge, the resource-engine adapter, and the
  voice services (`lyfe-voice`, espeak, tinyasr, transcribe).
- **Echo**: the Rust brain for an Echo-style desktop agent (`desktop-agent`,
  phases 2-6: control port, planners, safety gate, Echo session, vision, voice,
  instant commands, macros, and local history), plus the vendored `freefall-gate`
  crate (`freefall-gate`, also called echo-gate).

## Layout

- `echo/`
  - `apps/desktop-agent`: crate `desktop-agent`
  - `third_party/echo-gate`: vendored `freefall-gate`
  - `ECHO-LICENSE`: Echo licence text (also kept in `apps/desktop-agent/`)
- `jarvis/`
  - `apps/jarvis` (crate `jarvis-core`), `apps/jarvis-host`, `apps/jarvis-pill`,
    `apps/jarvis-voice-bridge`, `apps/resource-engine-jarvis`,
    `apps/jarvis-settings` (crate `jarvis-settings`, the settings screen)
  - `services/voice` (crate `lyfe-voice`), `services/voice-espeak`,
    `services/voice-tinyasr`, `services/voice-transcribe`
- `shared/`
  - `apps/`: `settings`, `notifications`, `resource-engine`,
    `resource-engine-bench`, `daily-core`, `automation/macros`, `workspaces`,
    `audio`, `session`, `weather`, plus the crates those need to resolve:
    `notepad`, `network`, `backgrounds`, `setup/launcher`
  - `crates/`: `hotkeys`, `design-tokens`, `ai-cli`, plus `clipboard-config`,
    `screenshot-config`, `syntax-highlight`
  - Small source files that other crates embed at compile time, copied from the
    same LyfeOS commit: `apps/tern-agents/pets.luau` and `sprite.luau` (used by
    `design-tokens`), `apps/calendar/windhawk/taskbar-clock-calendar.wh.cpp`
    and `os/make-stick.ps1` (used by the settings app tests),
    `apps/terminal/src/color_scheme.cpp` (used by the `design-tokens` tests),
    and `jarvis/apps/vault-mcp/src/guard.rs` (included by `jarvis-core`).
- `docs/`
  - `JARVIS-HANDOFF-v3.md`, `JARVIS-VOICE-*.md`, `jarvis/`, `desktop-agent/`,
    and `THIRD_PARTY.md` (third-party and licence notes from LyfeOS)
- `tools/fix-cargo-paths.mjs`: rewrites relative `path = ...` Cargo.toml
  dependencies for this layout. Run it again with
  `node tools/fix-cargo-paths.mjs`.

## Where the code came from

All code and docs were copied from
[heylyfe/LyfeOS](https://github.com/heylyfe/LyfeOS), branch `vibe/main`, at
commit `edf4e33e0407a77e823288dd5ecdaf7bcff38a36` (2026-12-24). Nothing in
LyfeOS was changed. The only edits are the relative `path` dependencies in the
copied `Cargo.toml` files, made by `tools/fix-cargo-paths.mjs`.

## Build (once Rust is set up)

The crates are standalone packages: there is no root workspace `Cargo.toml`.
Install Rust first (the crates ask for Rust 1.85 to 1.89 or newer, and some use
edition 2024), then build a crate from its folder:

```sh
cd jarvis/apps/jarvis && cargo build
cd echo/apps/desktop-agent && cargo build
cd jarvis/services/voice && cargo build
```

Other crates build the same way: `jarvis-host`, `jarvis-pill`,
`jarvis-voice-bridge`, `resource-engine-jarvis`, `voice-espeak`,
`voice-tinyasr`, and `voice-transcribe`. The first build fetches crates from
crates.io and `https://github.com/deegolol/echo` (pinned revision for
`freefall-*`). `voice-transcribe` also needs CMake to build
`transcribe-cpp-sys`.

Many parts are Windows-focused for now: `desktop-agent`, the `jarvis-pill`
overlay, and some `jarvis-host` features use Windows APIs. Linux support is in
progress: see [docs/INSTALL-LINUX.md](docs/INSTALL-LINUX.md) for the one-line
install and removal, and [docs/LINUX.md](docs/LINUX.md) for what runs on Linux,
how to build and start it, and what does not work yet.

## Install from a release zip

GitHub Releases has ready-built zips for Windows and Linux (the programs,
including the Echo desktop agent, the install and remove scripts, a short
`README.txt`, `ECHO-LICENSE`, `ECHO-GATE-LICENSE`, `THIRD_PARTY.md` and
`ECHO.md`). Echo stays off by default and starts from the same settings folder
as Jarvis.

- **Windows:** extract the zip and run `powershell -ExecutionPolicy Bypass -File .\install.ps1`, then `& "$env:LOCALAPPDATA\Jarvis\jarvis-settings.exe"`. The settings screen opens in its own native window with a tray icon. The Start menu gets a **Jarvis Settings** shortcut. Add `--open` to use the browser for debugging. See [docs/INSTALL-WINDOWS.md](docs/INSTALL-WINDOWS.md).
- **Linux:** extract the zip and run `bash ./install.sh`, then `"$HOME/.local/bin/jarvis-settings"`. The settings screen opens in a native WebKitGTK window; if WebKitGTK is missing it prints one line and falls back to the browser. Add `--open` for browser debugging. See [docs/INSTALL-LINUX.md](docs/INSTALL-LINUX.md).

CI (`.github/workflows/ci.yml`) runs `cargo check --locked` and
`cargo test --locked` on Ubuntu and Windows for the Jarvis/Echo crates and
all shared crates that have tests. A push to `main` and every pull request
run it. A tag such as `v0.1.0` runs `.github/workflows/release.yml`, builds
the release programs and attaches both zips to the GitHub release.

## Jarvis settings app

`jarvis/apps/jarvis-settings` is a local settings screen for Jarvis. Run it
from its folder and open the printed address (default `http://127.0.0.1:5199/`):

```sh
cd jarvis/apps/jarvis-settings && cargo run --locked
```

Options: `--port N`, `--host ADDR`, `--config FILE`, `--models-dir DIR`. It
binds to loopback unless `--host` says otherwise.

- **First-run setup:** asks in order 1) engine (llama.cpp, Strata or Magnitude,
  with the real release size for this PC and what it needs), 2) model, 3) quant
  (the real GGUF files with size, RAM/VRAM and SHA-256). Saves `active_engine`,
  `main_brain` and `main_quant`, downloads only what is missing, then starts
  the chosen engine.
- **Brain:** LFM 3 1.7B (recommended main, real quants Q8_0 default plus Q4_K_M,
  Q5_K_M, Q6_K, F16), Gemma 4 12B (recommended bigger, Q4_K), plus Qwen3 1.7B,
  Granite 4.0 1B, SmolLM2 1.7B Instruct and Qwen3 0.6B, each with its real
  quants, size, RAM/VRAM need and licence.
- **Engine options:** context size, KV cache type (`f16`, `q8_0`, `q4_0`) and
  GPU layers (Auto or 0 for CPU) are saved in Jarvis settings and applied when
  llama.cpp starts (`--ctx-size`, `--cache-type-k`/`--cache-type-v`,
  `--n-gpu-layers`). Strata and Magnitude say "not supported by this engine".
- **Pixel pet:** a Pixel pet section turns the pill pet on or off, picks any of
  the 15 built-in pets (4 new: owl, panda, bunny, turtle) and sets small,
  medium or large size. On Windows it sits at the left of the wake pill and is
  the tray icon; on Linux the setting is saved for the host, while the overlay
  and tray are Windows-only.
- **Engines:** llama.cpp (built-in), Strata and Magnitude, each with Start,
  Stop and its own log view on the same card; Strata and Magnitude have port
  settings (Strata also a profile file). Unsloth Studio stays store-only: it
  shows its download page and is never started or opened. Pressing an engine
  that is not installed opens the download pop-up: newest GitHub release that
  has a file for this PC, version, size, source link, free disk check,
  progress, SHA-256 verify, and a broken file is removed for a retry.
- **Models folder, model checker, storage:** change the folder; remove models
  (inside the folder) or downloaded engines; scan a folder and check `.gguf`
  format, header and size before adding. Every recommended model in the Model
  checker has a Download button: a stable Hugging Face GGUF link, exact file
  size, free disk check, SHA-256 check before the file is kept, progress,
  Cancel/Retry, and a Found pill once the file is in the models folder.
- **Monitor** (new section beside Settings, after the Strata layout): live
  tiles for context left (tokens and a bar from llama.cpp `/props` and
  `/slots`), VRAM used and total, power in watts, RAM used, and the loaded
  model per engine. Engines that do not report a value show "not reported"
  with the reason; a value is never guessed. VRAM total comes from the same
  Resource Engine sensor source the host uses (`WindowsSensorSource`), and
  usage from the running engine processes' GPU counters (`jarvis-core`
  diagnostics); RAM total from the same source. Power comes from `nvidia-smi`
  or Linux hwmon and is "not reported" otherwise. High-water marks are set
  in Monitor settings (VRAM 90%, context 85% by default); crossing one shows
  a clear warning line. **Unload model** asks for confirmation, then stops
  the running model engines and confirms they stopped, so games do not
  stutter.
- **Settings file:** `%APPDATA%\Jarvis\settings.json` on Windows,
  `$XDG_CONFIG_HOME/jarvis/settings.json` (or `~/.config/jarvis/settings.json`)
  on Linux. On first run it reads the old LyfeOS settings file once, read-only,
  through the shared `settings` crate and keeps the values under
  `legacy_lyfeos`. `jarvis-host` now reads this Jarvis settings file: engine
  model and port, main and bigger brain, the push-to-talk hotkey, hotkey
  clash checks, pill/echo flags, and the performance-mode answer (saved to
  `legacy_lyfeos.performance.mode`). Without `--llama-*` flags the host starts
  llama.cpp with the engine, model and key file saved by the settings screen;
  partial `--llama-*` flags are still an error. The LyfeOS file is never
  written. `Session` also reads the Jarvis settings file, with the same
  one-time read-only LyfeOS import, so it sees the mode saved from Jarvis.
- **Colours and sizes** come from the shared `design-tokens` crate (paper,
  cobalt, lilac, ink; light, dark and high-contrast themes; solid surfaces).

Tested on Linux x86_64: the crate's **77 unit tests** and one headless smoke
test pass, covering settings and legacy read-only import, the settings backend
host view, release choice (notes-only releases skipped), download stream,
SHA-256 verify, unpack, broken-file removal and retry with a local HTTP
server, the scan/import/remove flow, headless start/stop/log for llama.cpp,
Strata and Magnitude with fake programs (including graceful stop), Unsloth
store-only, monitor maths, warning thresholds at and around the marks,
llama.cpp `/props`+`/slots` parsing, HTTP probe with Bearer and 503
degradation, VRAM/RAM/power unreported cases, fake Linux sysfs GPU and hwmon
trees, and the server routes. The smoke test starts the real settings screen,
calls the Monitor and Settings routes, checks RAM against `/proc/meminfo` and
the saved file, then stops it and checks the port closes. A real llama.cpp
`b13708` release build was also downloaded from GitHub, verified, unpacked and
started headless with a real LFM 3 Q4_K_M file: the real binary loaded the
model, the Monitor read its `/props` and `/slots` stats, showed a context
warning, and Unload stopped it. Not tested: real Linux GPU/power readers on
AMD/NVIDIA hardware, real Windows monitor values (DXGI adapter total, PDH
process GPU memory, physical memory, `nvidia-smi`), real Strata/Magnitude
archives, or a real model download in the UI.

## Licences and attribution

- **Echo** crates come from [deegolol/echo](https://github.com/deegolol/echo)
  at pinned revision `7b57c7d4aa9463981968cca895da0ef5b35f9e6d` (Echo 1.0.5, brain 0.3.0), under the MIT
  licence (Copyright (c) 2026 Freefall contributors; Copyright (c) 2026
  deegolol and Echo contributors; built on
  [freefall](https://github.com/walidboulanouar/freefall), MIT). See
  `echo/ECHO-LICENSE`, `echo/apps/desktop-agent/ECHO-LICENSE`, and
  `echo/third_party/echo-gate/LICENSE`. `third_party/echo-gate` is vendored from
  that same revision; upstream now ships `src/agent.rs`, and every vendored
  source file matches it. Echo's optional local planner model (Qwen4-35B-A3B)
  and Echo Vision 1 are Apache-2.0; neither model is downloaded or shipped here.
  Apache-2.0 notices are in `docs/THIRD_PARTY.md`.
- **JARVIS and LyfeOS** crates keep their own licence metadata and notices. See
  `jarvis/apps/jarvis/THIRD_PARTY.md`, `docs/THIRD_PARTY.md`,
  `jarvis/services/voice/notices/`, `jarvis/services/voice-transcribe/notices/`,
  and the `LICENSE*` files inside the crates. Some first-party crates are marked
  `UNLICENSED` (for example `jarvis-core` and `lyfe-voice`), so no new licence
  is granted here.
