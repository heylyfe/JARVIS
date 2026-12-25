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

Many parts are Windows-focused for now: `desktop-agent`, `jarvis-pill`,
`jarvis-host` Windows features, and the settings app use Windows APIs. Linux
support is not done yet.

## Jarvis settings app

`jarvis/apps/jarvis-settings` is a local settings screen for Jarvis. Run it
from its folder and open the printed address (default `http://127.0.0.1:5199/`):

```sh
cd jarvis/apps/jarvis-settings && cargo run --locked
```

Options: `--port N`, `--host ADDR`, `--config FILE`, `--models-dir DIR`. It
binds to loopback unless `--host` says otherwise.

- **Brain:** LFM 3 1.7B (recommended main), Gemma 4 12B (recommended bigger),
  plus Qwen3 1.7B, Granite 4.0 1B, SmolLM2 1.7B Instruct and Qwen3 0.6B, with
  size, RAM/VRAM need and licence.
- **Engines:** llama.cpp (built-in, started and stopped here), Strata,
  Magnitude and Unsloth Studio. Pressing an engine that is not installed opens
  the download pop-up: newest GitHub release that has a file for this PC,
  version, size, source link, free disk check, progress, SHA-256 verify, and a
  broken file is removed for a retry.
- **Models folder, model checker, storage:** change the folder; remove models
  (inside the folder) or downloaded engines; scan a folder and check `.gguf`
  format, header and size before adding.
- **Headless engine:** Start/Stop for `llama-server` with `--no-webui` on
  127.0.0.1 and no console window on Windows, plus the last log lines.
- **Settings file:** `%APPDATA%\Jarvis\settings.json` on Windows,
  `$XDG_CONFIG_HOME/jarvis/settings.json` (or `~/.config/jarvis/settings.json`)
  on Linux. On first run it reads the old LyfeOS settings file once, read-only,
  through the shared `settings` crate and keeps the values under
  `legacy_lyfeos`. `jarvis-host` still reads the LyfeOS file for now.
- **Colours and sizes** come from the shared `design-tokens` crate (paper,
  cobalt, lilac, ink; light, dark and high-contrast themes; solid surfaces).

Tested on Linux x86_64: the crate's 40 tests pass, covering settings and
legacy import, release choice (notes-only releases skipped), download stream,
SHA-256 verify, unpack, broken-file removal and retry with a local HTTP
server, the scan/import/remove flow, and headless start/stop/log with a fake
program. A real llama.cpp `b13708` release build was also downloaded from
GitHub, verified, unpacked and started headless with a fake `.gguf`: the real
binary accepted the arguments, reported the UI as disabled, then failed to
load the fake model (exit code 1) and the log showed why. Not tested: real
model files and inference, Windows, or a real GitHub engine download other
than llama.cpp.

## Licences and attribution

- **Echo** crates come from [deegolol/echo](https://github.com/deegolol/echo)
  at pinned revision `e0195b65d5f128a620db471ea1a7adeadbde3153`, under the MIT
  licence (Copyright (c) 2026 Freefall contributors; built on
  [freefall](https://github.com/walidboulanouar/freefall), MIT). See
  `echo/ECHO-LICENSE`, `echo/apps/desktop-agent/ECHO-LICENSE`, and
  `echo/third_party/echo-gate/LICENSE`. `third_party/echo-gate` is vendored from
  that same revision; LyfeOS wrote its `src/agent.rs`.
- **JARVIS and LyfeOS** crates keep their own licence metadata and notices. See
  `jarvis/apps/jarvis/THIRD_PARTY.md`, `docs/THIRD_PARTY.md`,
  `jarvis/services/voice/notices/`, `jarvis/services/voice-transcribe/notices/`,
  and the `LICENSE*` files inside the crates. Some first-party crates are marked
  `UNLICENSED` (for example `jarvis-core` and `lyfe-voice`), so no new licence
  is granted here.
