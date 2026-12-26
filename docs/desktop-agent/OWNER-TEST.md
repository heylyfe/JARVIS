# Desktop Agent phases 4 to 6: owner test (Windows)

**Nothing ran on Windows or with a real microphone for this branch.** The automated tests ran on Linux with fake capture, UI Automation, input, planner, vision, voice, macro/history stores, and loopback backends. They did not use a real model, microphone, desktop, or cloud API. The steps below are for you to run explicitly on your PC; they are not a claim that the RX 9060 XT/Vulkan path, real Windows input, wake-word accuracy, or audio devices have been verified.

Use a normal, non-elevated user terminal throughout. No administrator rights, Windows service, Python runtime, or new background service is needed. `desktop-agent serve` holds both the existing control listener and the Echo session listener in one process. The JARVIS host is an existing explicit per-user process, not a service. Close any older Echo/Python brain first so it cannot hold the control file or port.

## Build and start the local planner

1. Build the agent:

   ```bat
   cargo build --release --manifest-path apps\desktop-agent\Cargo.toml
   ```

2. Supply your own pinned, Vulkan-capable `llama-server.exe` and LFM 3 1.7B GGUF. The agent never downloads a model, runtime, or server. Keep them outside Git, for example in `D:\LyfeOS\models`, check free space first, and review the model's license. Do not commit the GGUF, server binary, or other binaries.
3. Run `llama-server.exe --list-devices` and identify the RX 9060 XT entry. Do not assume that `Vulkan0` is correct after a driver or hardware change. Start the server in the same user session, replacing the model path and device with the verified values:

   ```bat
   llama-server.exe --model "D:\LyfeOS\models\LFM3-1.7B-Q4_K_M.gguf" --host 127.0.0.1 --port 8080 --device "Vulkan0" --gpu-layers 99 --ctx-size 4096 --parallel 1 --no-webui
   ```

   This is loopback-only and uses an unprivileged port. If the selected Vulkan device or an LFM operation is unsupported, stop and use the CPU fallback (`--device none --gpu-layers 0`) rather than elevating or changing drivers. Record the selected device and any errors; no VRAM or performance result is assumed.
4. Create `%APPDATA%\Jarvis\desktop-agent.json` with a text editor:

   ```json
   {
     "planner": "local",
     "llama_url": "http://127.0.0.1:8080/v1/chat/completions",
     "llama_model": "LFM 3 1.7B",
     "timeout_ms": 30000,
     "max_actions": 40,
     "send_screenshots": false
   }
   ```

   To use another engine or a second, bigger model, see [Choose the model and the engine](VOICE-CONTROL.md#choose-the-model-and-the-engine). `llama_url` may instead be the server base URL `http://127.0.0.1:8080`; the agent appends `/v1/chat/completions`. Set `llama_model` to the name reported by your server if it differs. The URL is validated as `127.0.0.1` only and redirects are disabled. `max_actions` caps screen actions per task (default 40). Environment overrides are `DESKTOP_AGENT_PLANNER`, `DESKTOP_AGENT_LLAMA_URL`, `DESKTOP_AGENT_LLAMA_MODEL`, `DESKTOP_AGENT_VISION_URL`, `DESKTOP_AGENT_VISION_MODEL`, `DESKTOP_AGENT_TIMEOUT_MS`, `DESKTOP_AGENT_MAX_ACTIONS`, `DESKTOP_AGENT_SEND_SCREENSHOTS`, and `DESKTOP_AGENT_PRIMARY_SEND_SCREENSHOTS`.

   LFM 3 1.7B is a **text-only** model, so `send_screenshots` defaults to `false`. The agent sends frame metadata and the validated UIA table as text by default; capture still supplies the frame references used by Echo's executor. Only set `send_screenshots` to `true` (or `DESKTOP_AGENT_SEND_SCREENSHOTS=true`) when every selected image recipient explicitly accepts OpenAI `image_url` content. This is the shared consent boundary for every image recipient. Without a vision endpoint it retains the phase-3 meaning for the primary planner; with vision configured, the primary stays text-only unless you separately opt in as described below.

## Run a typed task through Echo's Rust client

1. Start the brain:

   ```bat
   apps\desktop-agent\target\release\desktop-agent.exe serve --config "%APPDATA%\Jarvis\desktop-agent.json"
   ```

   It prints the existing `%APPDATA%\Jarvis\control-8765.json` endpoint and listens for Echo sessions at `ws://127.0.0.1:8765/v1/session`. The control endpoint still contains only the same `port` and per-run `token` fields used by Workspaces PR #101.
2. Start the existing Echo Rust Windows client/bar from the pinned Echo commit used by this project (`7b57c7d4aa9463981968cca895da0ef5b35f9e6d`, Echo 1.0.5) and connect it to that session URL. The client supplies screen capture, UI Automation, click/type input, the overlay, and confirmation UI; the agent does not download or bundle a client binary. Select **Guide** explicitly if the client offers a mode choice. Guide is the safe default: Echo points and says what to do, and you click.
3. Read and accept the client's screen-sharing disclosure only if you intentionally want to share the screen with this local brain. Type `open my inbox`. Watch for the **Echo is acting** indicator. In Guide, no acting line is posted to the app. Confirm and Deny verdicts always require your explicit answer; they are never auto-approved.
4. Press **Esc twice** to kill the session and release held input. The client also stops on your takeover where its mode rules allow it. If an elevated window prevents the hook from receiving Esc, click a normal-user window first or close the client terminal; do not elevate the agent to bypass this.
5. Stop the client, agent, and llama-server with Ctrl+C. Check that no model, server binary, screenshot, or other binary was written into the repository.

## Phase 6 instant commands, saved macros, and Echo history

These checks need no administrator rights and no model. You can stop `llama-server` before the instant-command and macro-replay checks to demonstrate that the fast path does not call it. No real-hardware timing is claimed; the branch's timing output comes only from fake capture/UIA backends.

### Instant commands

1. With the Echo Rust client in **Guide**, try `new tab` and `show desktop`. Expected: the corresponding `ctrl+t` or `win+d` line goes through the normal gate and Guide points instead of posting input.
2. With a visible enabled **Inbox** UIA element, try `open inbox` (also `open my inbox`). Try `switch to <app>` with the exact visible app/element name. Expected: one exact UIA match resolves immediately without a planner or vision call. A missing or ambiguous match stops with a visible error; it never falls back to a model.
3. Try a longer request such as `open my inbox and mark it read`. Expected: it remains an ordinary planner task rather than an instant match. Confirm/Deny behavior and **Esc twice** are unchanged.

### Save and replay a macro

1. Finish a short task successfully, then run `desktop-agent.exe history` and note its numeric task id. Only the last 20 finished tasks are available for recording.
2. While `desktop-agent serve` is running, save it with a name of your choice:

   ```bat
   desktop-agent.exe save-macro 1 "morning"
   desktop-agent.exe run-macro "morning"
   ```

   The second command explicitly starts a **Guide** replay. The plain JSON store is `%APPDATA%\Jarvis\echo\macros.json`; it contains command lines, UIA expectations, and screen fingerprints, not screenshots. There are at most 32 macros and five recorded actions per macro. Raw coordinates, direct element numbers, incomplete tasks, and tasks needing input are refused.
3. Replay once without changing the screen. Expected: each step is gate-checked again on a fresh frame. Then change the window content or remove the target and replay again. Expected: the replay stops at the changed screen or missing/ambiguous element rather than guessing or calling vision.
4. Save and replay a task containing a risky line such as `press alt+f4`, answering its original prompt explicitly. Expected: replay asks again. Deny and verify that no input is posted. Macros recorded in Drive, and every replay started while the client is in Drive, also require fresh confirmation. Guide remains the default and Drive is never enabled by a macro.

### Workspaces macro hook

After saving `morning`, use this in a project instead of a plain-language task:

```toml
agent_task = "macro:morning"
```

Activate the project with the Echo client connected in the same mode. Workspaces sends the existing token-authenticated `run_task` request with `text: "macro:morning"` and the optional `macro: "morning"` field. Ordinary `agent_task` requests are unchanged. Replay confirmation and screen/element checks still apply.

### Local Echo history

- `desktop-agent.exe history` prints at most the last 20 task ids, results, modes, and titles. When the agent is running it queries the same loopback control port; otherwise it reads `%APPDATA%\Jarvis\echo\history.json` directly.
- `desktop-agent.exe forget-history` clears the running agent's retained finished-task records and the local history file. Saved macros are kept. If the agent is not running, it clears the local file directly.
- History and macros stay on this PC. No history rows, macro contents, or screen fingerprints are uploaded. For an isolated test, set `DESKTOP_AGENT_STATE_DIR` to a temporary per-user folder before starting the agent and CLI; do not point it at a repository.

## Optional phase 4 vision fallback (off by default)

Use this only with a synthetic, non-sensitive custom-drawn window or canvas. The resolver first requires one exact, enabled UI Automation label match. Only a miss or an ambiguous UIA match can call the vision endpoint; an invalid, out-of-bounds, or missing vision answer stops the reply instead of guessing pixels.

1. Supply your own pinned, vision-capable GGUF and any projector file required by its model card. Echo Vision 1 is the planned Apache-2.0 option, but no exact file, quant, quality, or Vulkan compatibility is assumed here. Keep every model and binary outside Git and review its license. The agent never downloads them.
2. Identify the RX 9060 XT again with `llama-server.exe --list-devices`. Start a **second** server on loopback port 8081, replacing the model, projector, and device with your verified values:

   ```bat
   llama-server.exe --model "D:\LyfeOS\models\Echo-Vision-1.gguf" --host 127.0.0.1 --port 8081 --device "Vulkan0" --gpu-layers 99 --ctx-size 4096 --parallel 1 --no-webui
   ```

   If the model card requires a projector, add `--mmproj "D:\LyfeOS\models\your-projector.gguf"`. If Vulkan is unsupported, stop or use the documented CPU fallback; do not elevate or change drivers.
3. Stop `desktop-agent serve` and add these fields to its existing JSON config, preserving the planner fields:

   ```json
   {
     "planner": "local",
     "llama_url": "http://127.0.0.1:8080/v1/chat/completions",
     "llama_model": "LFM 3 1.7B",
     "vision_url": "http://127.0.0.1:8081/v1/chat/completions",
     "vision_model": "Echo Vision 1",
     "timeout_ms": 30000,
     "send_screenshots": true,
     "primary_send_screenshots": false
   }
   ```

   Both `vision_url` and `send_screenshots: true` are required for image fallback. Omitting `vision_url` keeps it off. The URL validator rejects HTTPS, localhost names, remote hosts, queries, fragments, and redirects. **When `vision_url` is present, the primary planner remains text-only by default even when `send_screenshots` is true.** Only an image-capable primary may set `primary_send_screenshots: true` (or `DESKTOP_AGENT_PRIMARY_SEND_SCREENSHOTS=true`); the shared `send_screenshots` boundary must still be on. LFM 3 1.7B must keep `primary_send_screenshots` false.
4. Restart the agent and Echo Rust client in Guide mode. Ask it to click a named control in your synthetic canvas, for example `click the green Test button`. Watch which path it uses and stop immediately if the target is wrong. No screenshot may go anywhere except 127.0.0.1. The separate Mistral planner is the only cloud image path, and only when you explicitly select it as described below.
5. Test a target that is not visible. Expected: a visible miss/needs-input result and no click. Test a risky line such as `press alt+f4` separately. Expected: Echo asks for explicit confirmation; vision never approves it. Stop both llama-servers when finished.

## Optional phase 5 voice through the existing JARVIS host

Voice reuse requires your existing TinyASR/eSpeak workers and models. The host does not supply or download them. See [the JARVIS host guide](../jarvis/HOST.md) for worker requirements, audio disclosure, hotkey conflicts, and cleanup. These steps use your real microphone and speakers only when you intentionally run them.

1. Build the existing host without elevation:

   ```bat
   cargo build --release --manifest-path apps\jarvis-host\Cargo.toml --features native-audio
   ```

2. Start `desktop-agent serve` and connect the Echo Rust client in **Guide** mode as above. Voice always sends `mode: "guide"` through the existing `%APPDATA%\Jarvis\control-8765.json` endpoint, unless `echo.voice_drive` is on (leave it off for this test). Set `FREEFALL_PORT` only if you deliberately used a different endpoint port.
3. Start the host with your existing worker paths, using the same isolated Settings file as your other JARVIS tests:

   ```bat
   cargo run --release --manifest-path apps\jarvis-host\Cargo.toml --features native-audio --bin jarvis-host -- run --enabled --tinyasr-worker "D:\tools\tinyasr-worker.exe" --tinyasr-model "D:\models\tinyasr.bin" --tinyasr-vad "D:\models\vad.bin" --espeak-worker "D:\tools\espeak-ng-worker.exe" --settings "%LOCALAPPDATA%\LyfeOS\Settings\config.json"
   ```

   Replace every placeholder with your own trusted files. Push-to-talk reuses `jarvis.host.push_to_talk_hotkey` (default `Ctrl+Alt+J`); no new hotkey setting was added. Alternatively, supply the host's existing `--wake-ref WAV` option with your recorded wake template.
4. Hold the configured push-to-talk hotkey, or wake with your template, then say **“Echo, open my inbox”** and release. Expected sequence: Listening, Thinking, and a Core prompt beginning `Confirmation required:`. **No Desktop Agent task may start yet.** Say `deny` and verify nothing starts; repeat and say `confirm` only if you intentionally want the Guide task.
5. After Core confirmation, watch the pill for **Acting**, then **Done** (Speaking can also appear for responses). Echo can still show a separate Confirm/Deny prompt for a risky line; the voice path never answers it for you. Say **“cancel”** or **“stop”** during a task and verify it stops. A new wake also attempts to stop the old task first. **Esc twice** remains the immediate Echo kill hook.
6. Stop the host with `q` then Enter, then stop the Echo client, agent, and llama-servers. Record the exact transcript, both confirmation prompts, pill sequence, and whether any input occurred before your explicit answers.

## Optional Drive mode (explicit Settings consent required)

Drive is off by default and is not enabled by a task, a WebSocket `drive_consent` field alone, or an environment variable. Quit Jarvis Settings from the tray (so the settings server cannot overwrite the file), stop the agent, then open the shared Jarvis settings file at `%APPDATA%\Jarvis\settings.json` and add or change only this entry inside its existing top-level `legacy_lyfeos` object, preserving every other value:

```json
"legacy_lyfeos": {
  "echo.drive_enabled": true
}
```

If the `legacy_lyfeos` object already has entries, add `"echo.drive_enabled": true` beside them and keep the commas valid. It is a plain `true` (not the old LyfeOS `{"type":"boolean","value":true}` shape). Set it back to `false` to revoke Drive. Reopen Jarvis Settings and restart `desktop-agent serve` after changing it. The Echo client must also explicitly request Drive consent; the brain refuses the session when either choice is missing. Echo's own launcher may additionally require its owner-token proof before it will start a Drive client; follow that launcher's normal per-user process and never put the token in source, logs, or Git.

Drive lets Echo move the mouse and type. Use it only after the Guide test passes and you understand the sharing disclosure. Risky lines still ask, user takeover and Esc-twice still stop, and setting `echo.drive_enabled` does not auto-approve any confirmation. The phase-5 voice path uses Guide unless `echo.voice_drive` is also on; test that with [VOICE-CONTROL.md](VOICE-CONTROL.md).

## Workspaces compatibility check

With the Echo Rust client connected in the same mode as the Workspaces request, activate a project containing, for example:

```toml
agent_task = "open my inbox"
```

Workspaces still reads `%APPDATA%\Jarvis\control-8765.json` and sends the same token-authenticated JSON-lines `run_task` request as PR #101. The response keeps the existing `value`/`error`, `task_id`, `state`, `notes`, `origin`, and `outcome` shape. `task_status`, `tasks`, and `stop` are forwarded to the connected session. If no Echo client is connected, or its mode differs from the request, the control request fails instead of claiming that input ran. Guide requests remain Guide; they never escalate to Drive.

## Optional Mistral planner

Mistral is off unless `"planner": "mistral"` is selected (or `DESKTOP_AGENT_PLANNER=mistral` is set). `mistral_model` defaults to `mistral-small-latest`. Set `MISTRAL_API_KEY` only in the current process environment, for example with PowerShell's `Read-Host`, and never put it in `desktop-agent.json`, source, logs, or a commit. The client uses `https://api.mistral.ai/v1/chat/completions`; no cloud request was made by the tests. Image upload is independently opt-in with `send_screenshots` and only for a model that supports it. The phase-4 `vision_url` never accepts a Mistral or other remote endpoint; this separate planner choice is the only way screenshots can leave loopback. With a vision endpoint also configured, Mistral receives images only when both `send_screenshots` and `primary_send_screenshots` are true.

Names and text of on-screen items stay on this PC by default. Mistral gets your task and whether earlier commands worked, and can still write `click @"name"`, which is looked up locally. To send it the item list too, set `"mistral_send_screen_text": true` (or `DESKTOP_AGENT_MISTRAL_SEND_SCREEN_TEXT=true`).

The default config path can be overridden with `--config PATH` or `DESKTOP_AGENT_CONFIG`. The shared Settings path can be overridden for a test with `--settings PATH`. Unknown planner JSON fields are rejected. See `docs/THIRD_PARTY.md` for the Echo prompt attribution and dependency licenses.

## Echo acting indicator owner checks — UNRUN

These steps use an isolated Settings file and do not overwrite the real per-user configuration. They require the pinned Echo Rust client; the agent does not supply a fake Windows client or claim that any of these checks has run.

1. From the repository root, run the portable checks:

   ```bat
   cargo test --locked --manifest-path apps\jarvis-pill\Cargo.toml
   cargo test --locked --manifest-path apps\settings\Cargo.toml
   cargo test --locked --manifest-path apps\desktop-agent\Cargo.toml
   cargo clippy --locked --manifest-path apps\desktop-agent\Cargo.toml --all-targets -- -D warnings
   cargo check --locked --manifest-path apps\desktop-agent\Cargo.toml --target x86_64-pc-windows-msvc --all-targets
   ```

   Expected on this branch's Linux runs: 30 pill tests, 38 Settings tests, 23 notifications tests, 38 JARVIS host tests, and 45 Desktop Agent tests pass; strict Clippy passes. The full Desktop Agent and JARVIS host MSVC checks are **blocked in `ring v0.17.14` because `lib.exe` is missing**. If your owner run reaches the same error, install the Visual Studio C++ build tools only through your normal approved process, or paste the exact error; do not claim an MSVC pass. The pill, Settings, and notifications MSVC checks passed separately in Linux cross-checks, but nothing executed on Windows.

2. Create an isolated file in PowerShell (not the real `%LOCALAPPDATA%` file):

   ```powershell
   $echoSettings = Join-Path $env:TEMP 'lyfeos-echo-indicator-owner.json'
   @'
   {
     "version": 2,
     "values": {
       "echo.drive_enabled": { "type": "boolean", "value": false },
       "echo.show_pill": { "type": "boolean", "value": true },
       "echo.show_outline": { "type": "boolean", "value": true },
       "jarvis.pill.show_over_fullscreen": { "type": "boolean", "value": false },
       "jarvis.pill.reduced_motion": { "type": "boolean", "value": false },
       "accessibility.reduced_motion": { "type": "boolean", "value": false }
     }
   }
   '@ | Set-Content -Encoding ASCII $echoSettings
   ```

   Start the agent with `desktop-agent.exe serve --config "%APPDATA%\Jarvis\desktop-agent.json" --settings $echoSettings` (use the release binary path from the build step). Connect the pinned client in **Guide** mode and run a short task that points, asks for confirmation, finishes, and can be stopped.

3. **Guide states:** expect the pill text `Echo · pointing`, then `Echo · waiting for you` when confirmation is needed, with `Esc Esc to stop` on active states. Expect `Echo · done` after completion and `Echo · stopped` after Esc Esc. There must be **no screen-edge outline in Guide**. Done/stopped remove the outline immediately and use one 200 ms pill fade-out; record the visible labels and approximate timing.

4. **Drive outline:** only after the Guide check passes, stop the agent, change only `echo.drive_enabled` to `true` in `$echoSettings`, restart with the same `--settings`, and explicitly consent to Drive in the client. During an actual acting step, expect `Echo · acting`, `Esc Esc to stop`, and a thin solid rose outline (3 physical pixels) around the **active monitor only**. While waiting for confirmation, expect the waiting pill and no acting outline. Guide must never show the outline even if Drive settings are present.

5. **Window behavior:** while the outline and pill are visible, click and type in an ordinary window underneath them. Both must be click-through, must never take focus or show a taskbar button, and must not obscure window content. The outline must be a solid edge only: no glow, blur, animated loop, or filled center. Move focus to another monitor and repeat; record monitor/DPI observations rather than assuming them.

6. **Settings independence:** with the agent stopped, set `echo.show_outline` to `false` and restart. Drive + Acting must show the pill but no outline. Restore it to `true`, set `echo.show_pill` to `false`, and restart. Drive + Acting must show only the outline. Set both to `false` and restart; neither may appear. Restore both to `true` afterward. These are independent default-on switches, not a single enabled flag.

7. **Reduced motion:** set either `jarvis.pill.reduced_motion` or `accessibility.reduced_motion` to `true` and restart. State changes and terminal hiding must be instant, with no fade. Restore both to `false`.

8. **Fullscreen/games/lock:** with `jarvis.pill.show_over_fullscreen=false`, run a fullscreen app or game and start an Echo state. Expect both indicators to stay hidden when Windows/Resource Engine reports busy or gaming. Set the value to `true` and repeat; they may show when busy/gaming, but must still hide on the lock screen. If the PC does not report the expected presence, paste that observation instead of treating it as a toggle failure.

9. **Stop, disconnect, and watchdog:** during Drive + Acting, press Esc Esc: the outline must disappear immediately and the stopped pill must fade once, then disappear. Disconnect or close the client without Esc: both must disappear immediately. To check the watchdog, keep the client/session visibly active but stop its event/heartbeat delivery using only a safe test method you understand; after 2 s without an event, both must hide and stay hidden until a fresh connection. Do not kill processes or suspend the whole PC merely to force this test. A hard client/agent crash must leave no orphan indicator process or top-level window; Windows destroys windows owned by a terminated process.

10. Stop the client, agent, and planner with Ctrl+C. Confirm no Echo pill/outline remains and no indicator thread/process keeps running. Remove the isolated file with `Remove-Item $echoSettings`. Set `echo.drive_enabled` back to `false` in the real Settings file if you changed it there; this isolated procedure did not change that real file.

11. **Paste back:** exact test totals and Clippy/MSVC output (especially any `lib.exe` error); Guide and Drive state sequences with approximate timings; active-monitor/DPI, click-through, focus, taskbar, and content-visibility observations; each Settings toggle result; reduced-motion, fullscreen/game, and lock-screen results; stop/disconnect/watchdog/crash cleanup results; and any unexpected behavior. Include the isolated Settings values you used, but never tokens, model paths containing private data, or other secrets.

**Again: nothing ran on Windows or with a real microphone. Real capture, UIA, instant/macro screen matching, Vulkan inference, vision quality, click/type input, the Echo pill/outline, physical Esc hook, wake word, STT/TTS, and audio devices remain owner-verification steps.**
