# v0.3.9 bug hunt: findings, fixes and tests

Follow-up to the six LyfeOS ports on `main` after v0.3.8. Released as v0.3.9.

Commits from this hunt (all on `heylyfe/JARVIS` `main`):

- `4f9062c3` Count every engine JARVIS uses as its own memory
- `7f820489` Report a lost microphone even when audio is queued
- `7c12865c` Keep the Echo session setup inside clippy's argument limit
- `0979a255` Format the quick-add today and tomorrow list
- `5de0c43c` Tell clippy the hotkey window is a handle, not a pointer to read

## Engines the host did not know it owned (memory pressure)

**Cause:** `run_live` built the list of own engine programs from the host's own
`--tinyasr-worker`, `--espeak-worker`, `--pocket-tts` and `--llama-server`
flags. In the normal path those flags are empty: the workers come from the
voice folder and the engine comes from Jarvis Settings. The settings-started
`llama-server.exe` is a child of `jarvis-settings.exe`, not `jarvis-host.exe`,
so `own_memory::ours` did not find it or its children by parent. Its memory,
and Pocket TTS or discovered worker memory, counted as some other program's
use of memory, so the resource sensors could unload JARVIS's own models on a
PC that was not short. On a PC with less than 16 GB RAM the engine is a large
share of memory, so the error is larger there. The unload path when memory
really is short is unchanged: `without` still subtracts own memory, and the
low-memory floors still apply.

**Fix:** `run_live` now records the workers it resolved (TinyASR, eSpeak,
Pocket TTS), and `llama_model` / `llama_model_from_settings` add the llama.cpp
server they use. `own_memory::engines_memory` also treats a process as an own
engine when its full program path matches one of those engine paths
(case-insensitive, `\\?\` prefix removed, `/` turned to `\`), so the engine
Jarvis Settings started is counted wherever it sits in the process tree. A
`llama-server.exe` started from another folder, Echo's model and apps JARVIS
opened are still not counted. `docs/jarvis/HOST.md` now says the engine counts
whether the host or Jarvis Settings started it.

**Tests:**

- `jarvis-host` `own_memory::tests::an_engine_started_by_settings_is_its_own_too`
- `jarvis-host` `own_memory::tests::on_a_pc_with_less_than_16_gb_its_own_models_still_count`
- `jarvis-host` `tests::llama_model_without_flags_comes_from_jarvis_settings` (also checks the server path is in the engine list)
- Existing and still passing: `only_the_engines_this_host_started_are_its_own`, `its_own_models_do_not_put_the_pc_under_pressure`, `a_pc_out_of_memory_counts_the_models_too`
- Windows only: `a_running_process_holds_memory` now also checks that the running program's path matches `current_exe` (compiled and run by the Windows CI job).

## A lost microphone's reason could be hidden by queued audio (voice)

**Cause:** when the capture stream cancelled, `capture_loop` looked only at the
first queued message. If audio had been queued before the device error, the
first message was audio, so the loop returned the generic "capture stream
stopped" and dropped the real device error. A lost microphone was still
reported as an error, not a silent success, but its reason was lost.

**Fix:** the loop drains queued messages until it finds the device error, and
falls back to the generic text only when no error was queued.

**Checked without a Windows PC:**

- `stops_stream` treats `Xrun`, `RealtimeDenied` and `DeviceChanged` as
  non-fatal, and `DeviceNotAvailable`, `StreamInvalidated`, `PermissionDenied`
  and `BackendError` as fatal. In cpal 0.18.2, `DeviceChanged` means the
  stream was rerouted and keeps running; WASAPI reports the default device
  going away as `DeviceNotAvailable` or `StreamInvalidated`.
- A fatal error sets `stream_cancel` before the callback returns, and
  `capture_loop` checks `stream_cancel` at the top of every pass and on each
  20 ms receive timeout, so a lost device or a stream that ends cannot spin
  forever. The worker pipeline stops with `VoiceError::AudioInput` carrying
  the device's message.
- Audio queue overflow (`dropped`) is still ignored so a CPU stall does not
  end the session.

**Tests (`jarvis/services/voice`, `--features native-audio`):**

- New: `cpal_io::tests::a_lost_device_error_is_reported_after_queued_audio`
- `cpal_io::tests::a_glitch_does_not_stop_the_stream_but_a_lost_device_does`
- Existing `capture_keeps_running_after_the_queue_drops_audio` still passes.

## Pill hotkey re-check

The pill's message loop (`jarvis-pill` `Overlay::pump`) dispatches every
message range except `WM_HOTKEY`, so the talk key stays in the thread queue
for `WindowsHotkey::pump`. The host pumps the hotkey before the renderer on
each pass and consumes only its own talk and panic IDs. The pill test
`pump_leaves_the_talk_key_for_its_owner` confirms a posted `WM_HOTKEY` is
still in the queue after the pill pumps; it runs in the Windows CI job.
Ctrl+Alt+J is registered with `RegisterHotKey` on the host thread, so another
window having focus or a fullscreen app does not take the key; if another
program already owns the combination, registration fails with the existing
message. A pill redraw or restart does not register or consume the hotkey.
Real focus, fullscreen and pill-restart checks still need a Windows desktop.

## Echo label-vs-field and hidden desktop icons

- Roles in the pinned Echo client: labels use `text`, pictures use `image`,
  documents use `document`. `uia.rs::is_passive` treats only those roles as
  passive, so a label is preferred over a field with the same name and a field
  is not skipped as passive. `find_unique` still requires one match. Checked
  against the client source; desktop-agent tests pass.
- Hidden icons: `vision.rs` adds "No item on the screen was listed. On the
  desktop, check that its icons are shown: right-click it, then View, Show
  desktop icons" only on a miss where no item was listed. With items listed,
  the message does not mention desktop icons.

**Tests:**

- `desktop-agent` `vision::tests::a_miss_on_an_empty_desktop_explains_hidden_icons`
- `desktop-agent` `vision::tests::a_miss_with_items_listed_does_not_blame_hidden_icons`
- Existing `tests/vision.rs` 7 tests pass (unique UIA match avoids vision, screenshots gated, etc.).
- Clippy fix: adding `recipient` made `serve_one_inner` take 8 arguments
  (clippy's limit is 7). `max_actions` and `recipient` are now one `Setup`
  value; no behaviour change.

Real desktop with icons shown and hidden, and live UIA label/field targets,
need Nate's PC.

## Quick-add at local midnight and "Put mine back"

- Quick-add resolves "today" and "tomorrow" from the local date (`parse` uses
  `now.with_timezone(&zone).naive_local()`), and the misspelling/short forms
  share the "tomorrow" / "demain" match arm, so they roll over at the same
  local midnight. Tests `tomorrow_near_midnight_stays_tomorrow` (23:30 local)
  and `today_tomorrow_across_a_local_midnight` (00:30 Paris, UTC date still
  the day before) pass, as do all quick tests.
- "Put mine back" (`backgrounds`): `report` names a failed part and still
  tells the other part; `took` treats a Windows error as success when the
  change actually landed by reading the picture back; `restore_lock` fails
  without forgetting the copy; `restore_desktop` puts each monitor's own
  picture and layout back and ignores an unplugged monitor. The wallpaper
  unit tests in `wallpaper.rs` are Windows-only; they compile under the
  Windows cross clippy check and run in the Windows CI job. The Linux
  container cannot run them, so a green Windows CI job is the check here.

## Full checks

- Linux: `cargo test --locked` for the workspace crates passed, including
  `--features native-audio` for voice and host, except `jarvis-window`, which
  cannot build in this container because `glib-2.0` / `gobject-2.0` pkg-config
  files are missing (same as v0.3.8). `echo-gate` mock parity passed 13/13
  (fixture fetched from the pinned Echo client, not committed).
- Linux clippy: the workspace crates exit 0 with pre-existing warnings. This
  work's warnings fixed: `own_memory.rs` unused `PathBuf` and dead `path_key`
  on non-Windows; `desktop-agent` `session.rs` too many arguments (from the
  label-vs-field port). Remaining warnings are pre-existing (for example
  `jarvis-host` `main.rs` unused `ECHO_PANIC_HOTKEY` on Linux and a needless
  borrow).
- Format: the repo is not rustfmt-clean before this work (11 of 29 crates have
  pre-existing diffs). The new files from the ports are clean; the only new
  formatting diff was the quick-add arm in `quick.rs`, fixed. No other new
  hunk from this work changes rustfmt output.
- Windows: cross clippy on Linux for 24 of 29 crates exited 0. 4 crates
  (`jarvis-settings`, `jarvis-window`, `jarvis-host`, `desktop-agent`) could
  not be cross-compiled because `x86_64-w64-mingw32-gcc` is missing for
  `ring`'s C/asm build (no root in the sandbox). `shared/crates/hotkeys`
  failed Windows clippy on a pre-existing deny lint
  (`clippy::not_unsafe_ptr_arg_deref`, `windows.rs:36,37,43`) on the two
  functions that pass a window handle through to Win32. Allowing the lint on
  those two functions makes its Windows cross clippy exit 0; the handle is not
  read in Rust. Windows CI compiles and runs the tests for all 29 crates,
  covering the Windows-only code and tests above.
- CI: both the Linux and Windows jobs passed for the bug-hunt commits above.

## Regressions checked against v0.3.8

Focused tests rerun and pass:

- First-run setup: `jarvis-settings` `setup_start_saves_engine_model_and_quant`,
  `setup_start_claims_the_wizard_so_a_second_window_cannot_start_it`,
  `first_run_imports_lyfeos_values_read_only_and_never_writes_it`.
- Download resume: `partial_left_by_a_killed_app_resumes_with_range_after_restart`.
- Tray quit during Echo task:
  `quit_stops_echo_task_before_exit_and_a_missing_agent_is_ignored`.
- Panic stop mid-click: `desktop-agent`
  `panic_stop_mid_click_keeps_the_click_for_undo_and_runs_nothing_more`.
- Two settings screens: `two_settings_screens_see_each_others_saves`;
  engine death during a download:
  `engine_that_dies_during_a_download_restarts_only_after_the_download_ends`.

## Still needs Nate's Windows PC

- Push-to-talk Ctrl+Alt+J: pill focused, another app fullscreen, after a pill
  or host restart, and with another app already owning the keys. Plus check
  nothing else takes `WM_HOTKEY`.
- Voice with a real microphone: `Xrun` glitch keeps listening; `RealtimeDenied`
  and a speaker/device reroute (`DeviceChanged`) keep the stream alive;
  unplugging the microphone or wiping its driver reports the real device
  error once, stops the session and does not spin; a lost mic still shows an
  error.
- Memory on a PC with less than 16 GB RAM, with llama-server started by Jarvis
  Settings (not by the host) and a discovered Pocket TTS, TinyASR or eSpeak
  worker: own engine is not unloaded when the PC is not short; it still
  unloads when memory really is short (open a memory hog or trigger a
  low-memory event).
- Echo with desktop icons shown and hidden; label vs field targets on a live
  window; live UIA client checks.
- "Put mine back" after a failed part (lock screen or one monitor fails): the
  message names the failed part; putting it back again fixes only that part;
  an unplugged monitor is ignored; the false Windows error still ends with
  the picture and lock screen back.
- Quick-add at local midnight on the real clock (set the clock near 23:59 and
  00:01): "dentist tomorrow 3pm" and "dentist tommorow 3pm" land on the next
  local day.
- Regressions on real Windows: first-run setup, model download and resume,
  tray quit during a live Echo task, panic stop mid-click, two settings
  screens, and a rebuild/reinstall from the new commits (no release zip was
  cut).
