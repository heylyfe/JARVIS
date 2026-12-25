# jarvis-host

Small per-user host that connects `VoicePipeline`, JARVIS Core, the wake pill, and Resource Engine policy. It has no autostart, installer, service, administrator step, or registry write. **It is off by default and starts nothing when run without an explicit command.**

**Status: prototype verified only with Linux fakes and scripted OS-process fixtures. Nothing has run on Windows or with a real microphone.** Live Windows audio, overlay, sensors, global hotkeys, app launching, worker recovery, and gaming compatibility remain owner-verification items.

## Commands

```text
jarvis-host                         # off; prints usage and starts nothing
jarvis-host mic-test                # bounded scripted-audio pill + level-meter test
jarvis-host run --enabled ...       # explicit live Voice startup
```

Live mode requires Windows, `--features native-audio`, and explicit TinyASR/eSpeak worker and model paths. `--vault-root DIR` selects a Notepad vault; the default is `%USERPROFILE%\Documents\LyfeOS Notes`. TinyASR and eSpeak NG remain separate one-shot OS processes; no GPL provider is linked into the host. A crashed ASR/TTS process is retried once in a fresh process. Timeouts and cancellation are not retried.

## Settings

The host reads the Jarvis settings file that `jarvis-settings` writes (`%APPDATA%\Jarvis\settings.json` on Windows, `~/.config/jarvis/settings.json` on Linux; `--settings FILE` selects another file). On first run the legacy LyfeOS values are imported read-only and kept under `legacy_lyfeos`; the LyfeOS settings file is never written. The host reads the push-to-talk hotkey (and checks clashes with the shared hotkey list), the pill and echo flags, the main and bigger brain, and the local engine values. Performance-mode spoken commands save `performance.mode` to the Jarvis file (in `legacy_lyfeos`), and `Session` reads the Jarvis file too with the same one-time read-only LyfeOS import. Bigger models come from the Jarvis settings file through `jarvis_settings::backend::JarvisBackend`; `EchoSettings` in `desktop-agent` is no longer loaded by the host.

On Linux the host builds and starts in console mode: `mic-test` runs scripted audio, the pill states print in the terminal, and Enter toggles push-to-talk. The overlay pill, global hotkey, game sensors and live microphone audio are not available there yet; see [docs/LINUX.md](../../../docs/LINUX.md).

`--llama-server`, `--llama-model` and `--llama-key` are still accepted, and must be given together. Without any `--llama-*` flags the host uses llama.cpp, the main-brain `.gguf` and the API key file saved by the settings screen (port, context, threads and GPU device from the settings engine). Partial `--llama-*` flags are an error.

Push-to-talk is the default. Supplying `--wake-ref WAV` enables the template wake-word detector instead. Time, sums, music control, timers, reminders, the weather, performance modes, lock and sleep need no model. LFM 3 (`--llama-...`) and Peter's voice (`--pocket-...`) are optional, see [the host guide](../../docs/jarvis/HOST.md#quick-answers-lfm-3-and-peters-voice).

## Voice commands for apps

| Exact spoken phrase, case-insensitive | Per-user app launched after confirmation |
| --- | --- |
| `open notepad`, `launch notepad` | `%SystemRoot%\System32\notepad.exe` |
| `take a screenshot`, `take screenshot`, `open snipping tool` | `%SystemRoot%\System32\SnippingTool.exe` |
| `open sketch`, `launch sketch` | `%LOCALAPPDATA%\Programs\LyfeOS\sketch\launch.exe` |
| `open media`, `launch media`, `play music` | `%LOCALAPPDATA%\Programs\LyfeOS\media\launch.exe` |
| `open automation`, `launch automation` | `%LOCALAPPDATA%\Programs\LyfeOS\automation\launch.exe` |
| `open launcher`, `launch launcher` | `%LOCALAPPDATA%\Programs\LyfeOS\launcher\launch.exe` |
| `open review`, `launch review`, `review changes` | `%LOCALAPPDATA%\Programs\LyfeOS\review\launch.exe` |

The table is fixed in `src/apps.rs`. Startup resolves the system executables and any installed per-user Setup launchers; missing Sketch/Media/Launcher launchers are skipped so they do not prevent host startup. Core allowlists only the exact canonical files that were found; an arbitrary `open PATH` transcript is not authorized by this table. Every launch returns a Core confirmation prompt. Say `confirm` or `deny`, or type `:confirm ID` / `:deny ID` and press Enter. Nothing launches before confirmation.

`play macro NAME` (also `run macro NAME`, `joue la macro NAME`) plays a macro saved in Automation. JARVIS says what it will do and waits for a yes every time. A name it does not know is answered aloud with the saved names.

The screenshot phrase opens Snipping Tool for the current user; it does **not** capture or save an image automatically. `play music` only opens Media; it does not select or play a track. Launcher keeps its normal startup behavior and can remain hidden until its configured hotkey is pressed. No Sketch app exists in this repository; the owner confirmed the standard Setup component ID `sketch` as the command default, but its stable launcher and actual behavior remain owner-verification items. Launch uses the existing Core `NativeLauncher`/`ShellExecuteW` path without elevation. A launch receipt does not prove window state, playback, or a successful capture.

## Desktop Agent voice tasks

After the normal wake word or push-to-talk, the explicit phrase `Echo, open my inbox` (also `Echo open my inbox`) routes to the `desktop_agent` Core tool. Core always asks for confirmation before the host calls the existing Desktop Agent control endpoint. The request uses the same token-authenticated JSON-lines wire as Workspaces and always selects **Guide**, never Drive. Say `confirm`/`yes` or `deny`/`no`; typed `:confirm ID` and `:deny ID` also work.

The accepted receipt is asynchronous and explicitly unverified. The host polls `task_status` every 250 ms, mapping a running task to the pill's **Acting** state and a completed task to **Done**. `cancel`, `stop`, a voice cancellation event, a new wake, or host shutdown requests `stop` for the active task. Echo's separate safety-gate Confirm/Deny prompts still require the user and are never auto-approved. The endpoint defaults to `%USERPROFILE%\.freefall\control-8765.json`; `FREEFALL_PORT` selects a different existing endpoint port. If Desktop Agent is not running, the confirmed start fails visibly.

## Read a Notepad note aloud

Say `read my note NAME aloud` or `read my note aloud NAME`, for example `read my note shopping aloud`. Names are case-insensitive Markdown file stems—the part before `.md` or `.markdown`—not paths, extensions, or fuzzy matches. Hidden entries and symlinks are skipped. A missing or duplicate name produces a spoken error rather than choosing a file.

The host reads the file directly and returns `Reading note NAME. ...` through the existing separate local eSpeak worker. It does not open Notepad, create or rebuild the vault index/cache, send note contents through Core or an LLM, or write to the vault. The explicit read command is the consent; no launch confirmation is added. Whitespace is collapsed for speech, Markdown is not rendered, and unsupported control characters are rejected. Scans are capped at 4,096 entries and 32 directory levels; reads are capped at 64 KiB and 7,000 characters so the existing 8,000-character TTS limit is not exceeded.

## Push-to-talk hotkey

`jarvis.host.push_to_talk_hotkey` defaults to `Ctrl+Alt+J`. It requires at least two modifiers, including Ctrl or Alt, plus one supported non-modifier key. Enter remains a console fallback. Wake-word mode and `mic-test` do not register a global hotkey.

Startup rejects malformed values, and keys that another shortcut in the [shared list](../../crates/hotkeys/README.md) has. Windows `RegisterHotKey` is the final authority for conflicts with other applications; failure stops live startup with the normalized hotkey and OS error instead of silently choosing a replacement. Press starts an utterance and releasing any required key ends it. Tests use a fake backend and never register a global shortcut.

Resource Engine runs in-process and is polled once per second using `WindowsSensorSource` on Windows; this is not an external engine IPC service. The pill starts suppressed, hides on sensor failure, and requires two fresh samples after a failure before unsuppressing. `jarvis.pill.show_over_fullscreen` defaults to false. The game allowlist defaults to empty, which means foreground games are not classified as Gaming; Windows full-screen/presence suppression still applies. Use `--game-allowlist FILE` to opt specific executable paths into Resource Engine game evidence.

See [the host and owner guide](../../docs/jarvis/HOST.md) for architecture, exact live commands, expected output, app/note/hotkey checks, gaming checks, cleanup, and what to paste back.

## Local verification

```text
cargo fmt --package jarvis-host -- --check
cargo test --locked -- --test-threads=1
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked --all-targets --target x86_64-pc-windows-msvc
cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo check --locked --features native-audio --all-targets --target x86_64-pc-windows-msvc
cargo clippy --locked --features native-audio --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo run --locked --bin jarvis-host -- mic-test
cargo check --locked --features native-audio --all-targets
```

The current Linux suite has **37 passing tests**: the previous 29 plus seven fake Desktop Agent voice/host tests and one end-to-end risky-line test through Echo's real session gate. Windows is expected to report **33** because the three process fixtures and the Linux-only no-registration test do not run there. The new tests use fake voice, capture, UIA, input, planner, vision, and Desktop Agent ports; no real microphone, model, or desktop is used. Formatting and strict Linux Clippy are checked for this branch. **Nothing ran on Windows or with a real microphone.** Any MSVC result is reported separately and does not prove Windows behavior.
