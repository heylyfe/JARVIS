# Owner runbook — resource-engine-bench

## Purpose and safety

Use this tool on the owner’s Windows 11 PC to record resource signals and replay policy decisions. It does not execute directives, inject into games or JARVIS, display an overlay, change settings, or require elevation.

- Run every interactive step as the owner. Agents must not steal focus, inject input, or change display settings.
- Save work and close unrelated heavy applications before recording.
- Stop immediately on a game/anti-cheat warning, driver reset, crash, or unexpected sensor error. Do not retry automatically.
- Do not use the allocator to force exhaustion. The default 512 MiB hold may not cross a policy threshold; that is a valid result.
- Treat all thresholds as proposals. This tool measures signals and policy responses; it does not prove FPS improvement, compatibility, or sensor accuracy.

## 1. Build on the owner PC

From `apps/resource-engine-bench` in the repository:

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --release --locked --target x86_64-pc-windows-msvc
$bench = "$PWD\target\x86_64-pc-windows-msvc\release\resource-engine-bench.exe"
New-Item -ItemType Directory -Force runs | Out-Null
```

No installation is required. Record the Rust version, Windows edition/build, AMD chipset/graphics driver versions, power mode, display resolution/refresh rate, and running background apps before the sessions.

## 2. Prepare the gaming allowlist

Create `games.txt` as UTF-8 with one exact executable path per line, for example:

```text
C:\Games\Example\game.exe
```

Matching is case-insensitive and occurs at recorder startup. Restart the recorder after editing the file. Unknown full-screen applications do not become games merely because they are full-screen.

## 3. Idle and standby session

```powershell
& $bench record --output runs/idle.jsonl --duration-seconds 300 --idle-timeout-seconds 30
```

Leave the PC idle. The 30-second timeout is deliberately short for this measurement so the derived `idle_profile` can be observed; it is not a proposed production standby policy. Move the mouse or press a key after the idle portion and let the recording finish.

Check `runs/idle.summary.json` for sample count, warnings, adapter identity, and replay transitions. The default production-style timeout is 900 seconds; use `--idle-timeout-seconds 0` to disable the heuristic.

## 4. Game session

```powershell
& $bench record --output runs/game.jsonl --duration-seconds 600 --game-allowlist games.txt
```

Start the allowlisted game manually within the first 30 seconds. Use a fixed game build, preset, resolution, refresh rate, and repeatable route. Let the recorder exit automatically rather than focusing its console during play.

Record the exact game executable/build, anti-cheat presence, route, settings, and any warning or crash. Do not change game or driver settings during the run. The JSONL retains foreground executable path, allowlist match, QUNS, window/monitor rectangles, fullscreen percentages, and derived game evidence so false positives can be reviewed.

## 5. JARVIS model-load session

### 5A. System-wide signals from the separate executable

```powershell
& $bench record --output runs/jarvis-system.jsonl --duration-seconds 300
```

Start the approved JARVIS model load manually after approximately 60 seconds. Record model/runtime versions, context size, GPU-offload settings, and load start/end times.

This recording is valid for system CPU, commit/RAM, foreground, idle, and power signals. **Its DXGI records identify `resource-engine-bench.exe`, not JARVIS. Do not use them as JARVIS VRAM measurements.**

### 5B. Required worker VRAM measurement

`IDXGIAdapter3::QueryVideoMemoryInfo` reports the calling process’s budget and usage. A separate recorder cannot obtain JARVIS worker VRAM through that API.

For actual model VRAM, host `WindowsSensorSource` inside the relevant inference worker and export the same JSONL schema, or provide equivalent worker DXGI samples through the versioned app/JARVIS contract. Verify that each `gpu_memory.process_id` and `process_name` identifies the intended worker. No injection is permitted.

`apps/resource-engine-jarvis` provides `windows_worker_exporter` and `WorkerSensorExporter` for a Rust worker or Core provider to do this at 1 Hz. The exporter writes the bench JSONL schema, checks the calling process identity against every record, and emits `not measured:` error records on sensor or identity failure. A complete measured file can be replayed directly:

```powershell
& $bench replay --input runs/jarvis-worker.jsonl --output runs/jarvis-worker.replay.json
```

The adapter does not modify or automatically instrument an existing external `llama-server`. The owner/integrator must explicitly link and call the exporter inside the intended worker, or provide an equivalent native worker-hosted export. Do not run a separate exporter and relabel its output as JARVIS. If that worker-hosted integration is unavailable or unverified, report **JARVIS local/non-local VRAM: not measured**. Do not substitute bench-process values, allocated VRAM as compute load, or a global-free-VRAM estimate. See [the adapter contract](../resource-engine-jarvis/README.md#worker-hosted-vram-export) for the API and limits.

## 6. Capped memory-pressure session

```powershell
& $bench record --output runs/pressure.jsonl --duration-seconds 180 --hold-memory-mib 512 --memory-cap-mib 512 --idle-timeout-seconds 0
```

The recorder touches and holds 512 MiB for the session. The request cannot exceed the cap, and the cap cannot exceed the hard maximum of 2048 MiB. RAII releases the allocation on return; the OS reclaims it on process exit. A summary is written only after a completed recording loop, so an abrupt termination can leave no summary even though the OS still reclaims the memory.

Record commit and available RAM before and after the session. Do not increase the allocation merely to force 90%/95% thresholds. Use the synthetic fixture below to test those transitions without risking the PC:

```powershell
& $bench replay --input tests/fixtures/session.jsonl --output runs/fixture.replay.json
```

The fixture is synthetic and must never be reported as an owner measurement.

## 7. Replay recordings

`record` automatically replays a completed error-free recording and embeds the result in its summary. To reproduce or write a separate replay summary:

```powershell
& $bench replay --input runs/idle.jsonl --output runs/idle.replay.json
& $bench replay --input runs/game.jsonl --output runs/game.replay.json
& $bench replay --input runs/jarvis-system.jsonl --output runs/jarvis-system.replay.json
& $bench replay --input runs/pressure.jsonl --output runs/pressure.replay.json
```

Every transition includes its timestamp, previous/new state, reason, directive ID, residency action and tier, scan percentage, specialist-load permission, cancellation flag, and budgets. These are computed actions only; none is executed. A recording containing an error record is rejected rather than replayed as if complete.

## 8. What to paste back

Paste the following small artifacts and notes, not an unreviewed dump:

1. Each `*.summary.json` and `*.replay.json` produced above.
2. The exact commands, UTC start/end times, and any early termination.
3. Windows build, AMD driver versions, Rust version, power mode, display settings, and background-app notes.
4. For games: executable/build, anti-cheat presence, route, preset, resolution, refresh rate, warnings, and crashes.
5. For JARVIS: model/runtime versions, context and offload settings, load timestamps, explicit confirmation of worker identity for any VRAM data, and the worker JSONL/replay summary when a complete measured export exists. If worker-hosted DXGI is unavailable or any `not measured:` record occurs, state `JARVIS VRAM: not measured` and include the error summary rather than claiming a partial measurement.
6. For pressure: requested bytes, cap, release result, and before/after commit and available RAM.
7. The allowlist entry count and adapter index/name/LUID/node. Redact executable paths if desired; retain `process_id` and `process_name` so DXGI ownership is unambiguous.
8. Every sensor warning/error and `replay_error`, or state explicitly that none occurred.

Keep raw `*.jsonl` files locally for follow-up because they can be large and contain executable paths. Provide them only through an agreed private channel when requested. Do not paste credentials, tokens, model weights, or unrelated personal data. Identify synthetic fixture results separately from owner-PC measurements.
