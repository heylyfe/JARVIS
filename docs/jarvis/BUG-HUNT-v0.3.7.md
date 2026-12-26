# v0.3.7 bug hunt: findings, fixes and tests

Follow-up to v0.3.7 on `main`. No tag was cut.

## q-moon wake phrase

**Cause:** the phrase itself was fine and the model could hear it, but the
TinyASR Silero VAD drops speech that starts almost at the first sample.
`q-moon.wav` is "How far away is the moon?" starting at 0.01 s. With 0–0.42 s
of leading silence the worker returned an empty transcript; with 0.5–0.6 s it
returned "How far away in the moon?". The other four phrases have enough lead
silence, so only this one failed.

**Fix:** `voice-tinyasr` pads each segment with 600 ms of lead silence
(`LEAD_SILENCE_MS`, `with_lead_silence`) and shifts the word timings back
(`unpad_words`). No host VAD pre-roll and no replacement phrase were needed.

**Tests:**
- `voice-tinyasr` unit: `provider::tests::lead_silence_has_600_ms_of_zeros_before_the_speech`, `provider::tests::words_move_back_after_the_lead_silence_is_removed`
- `voice-tinyasr` real-model (ignored unless model paths are set): `process_contract::short_question_that_starts_at_once_is_heard` (fixture `tests/fixtures/moon-question.wav`, phrase "How far away is the moon?")

## Downloads

**Found:**
- A killed app left a `.part` file; a complete `.part` was deleted and fetched
  again instead of being verified and reused.
- A stop during unpack (disk full) or replace deleted the already verified
  download, so Retry had to download the whole file again.

**Fix:** a complete `.part` (length equals the catalog size) is hashed and its
digest checked; when valid it is reused without a new download. A verified
download is kept on unpack and move failures. Messages say whether a complete
file or a partial file was kept.

**Tests** (`jarvis-settings` `download::tests`):
- `partial_left_by_a_killed_app_resumes_with_range_after_restart`
- `disk_full_download_keeps_the_partial_and_retry_resumes_from_where_it_stopped`
- `verified_partial_survives_a_failed_replace_and_retry_reuses_it_without_downloading`

## Model checker

**Found:**
- A catalog file with the exact listed size was accepted by size alone, even
  when the GGUF metadata named a different model.
- A folder the scanner could not read was skipped as if it were empty.

**Fix:** read the first GGUF metadata entries (`general.architecture`,
`general.name`, `general.basename`, `general.size_label`) for catalog file
names and report a clear contradiction: right size but a different model.
An unreadable top folder now returns an error ("Cannot read folder ...");
unreadable nested folders are listed in the report note.

**Tests** (`jarvis-settings` `scanner::tests`, `catalog::catalog_model_identity`):
- `scan_flags_a_right_size_catalog_file_that_holds_the_wrong_model`
- `unreadable_folder_is_reported_instead_of_looking_empty` (Unix only)

## Two settings screens, engine death during a download, tray quit

**Found:**
- Settings reads used an in-memory copy. A second open settings screen (or
  host) did not see saves from the first, and its next save could overwrite
  them with old values.
- The engine watchdog could restart a dying engine while a download was still
  active, possibly replacing files the download was installing.
- Tray Quit and window close stopped managed engines but sent nothing to Echo,
  so a running screen task kept clicking after Jarvis exited.

**Fix:**
- `settings_snapshot` reloads the settings file from disk, so reads from every
  screen show the latest saves.
- `watchdog_tick` still refreshes engine status during an active download but
  skips the restart until downloads finish, then restarts once.
- `echo_control::request_stop` sends `{"op":"stop"}` to Echo; `AppState::stop_for_quit`
  stops Echo and then managed engines, used by tray Quit and window close.

**Tests:**
- `jarvis-settings` `server::tests::two_settings_screens_see_each_others_saves`
- `jarvis-settings` `server::tests::engine_that_dies_during_a_download_restarts_only_after_the_download_ends`
- `jarvis-settings` `server::tests::quit_stops_echo_task_before_exit_and_a_missing_agent_is_ignored`
- `jarvis-settings` `echo_control::tests::stop_request_reaches_the_desktop_agent_with_its_token`

## Echo panic stop mid-click

**Found:** freeze or pause cut off an in-flight screen action, but a click
that had already landed could be forgotten (no undo entry), and a late result
could let later lines run.

**Fix:** the cut-off command is held in `Task.cut_off`. A late successful
result is added to the task's undo list; no later step runs.

**Test** (`desktop-agent` `session::tests`):
- `panic_stop_mid_click_keeps_the_click_for_undo_and_runs_nothing_more`
- Existing freeze tests still pass: `freeze_during_action_guard_pauses_then_resumes`, `freeze_stops_actions_at_once_and_refuses_work_until_resumed`

## Quiet hours crossing midnight and a timer set inside quiet hours

Checked and covered; the minute window logic itself was already correct
(`QuietHoursConfig::is_quiet_minute` wraps `start > end`). A timer confirmed
or ringing in quiet hours is silent and still shows its pill notice.

**Tests:**
- `jarvis-host` `watch::tests::quiet_hours_crossing_midnight_follow_the_clock_and_clear_at_the_end` (new `HostWatch::with_clock` test hook)
- `jarvis-host` `tests/bughunt.rs::a_timer_set_inside_quiet_hours_confirms_silently_and_rings_without_sound`
- Existing: `an_overdue_timer_in_quiet_hours_shows_the_pill_notice_without_speaking`

## Still needs Nate's Windows PC

- Real Echo UIA clicks, overlay, freeze mid-click on a live window, and tray
  Quit during a live screen task.
- Real Windows installer, microphone, speaker, hotkey, wake-word and PTT
  checks with the rebuilt TinyASR worker.
- Windows CI must also build `jarvis-window`; it could not be compiled in the
  Linux container here (missing `glib-2.0`).
