# Resource engine bench

A small Windows recorder and deterministic replayer for the resource-engine policy core. It records supported signals at 1 Hz, writes JSONL and JSON summaries, and computes the directives that the policy core would issue. It has no directive sink and never executes an action.

## Build and test

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --manifest-path ../resource-engine/Cargo.toml
cargo check --locked --target x86_64-pc-windows-msvc
```

The `windows` dependency is target-gated. Linux tests use recorded fixtures and do not load Windows DLLs. The MSVC command is a compile-check, not runtime or anti-cheat validation.

## Commands

```sh
resource-engine-bench record --output runs/idle.jsonl --duration-seconds 300
resource-engine-bench record --output runs/game.jsonl --game-allowlist games.txt
resource-engine-bench record --output runs/pressure.jsonl --duration-seconds 180 --hold-memory-mib 512 --memory-cap-mib 512
resource-engine-bench replay --input runs/idle.jsonl --output runs/idle.replay.json
```

`record` samples once per second until `--duration-seconds` expires or Ctrl+C is pressed. It writes `<name>.jsonl` and `<name>.summary.json`, then replays the recording and includes transition/action details in the summary. `replay` reads an existing JSONL file, prints every transition and would-be action, and optionally writes a replay summary.

Recording options:

- `--game-allowlist <file>`: UTF-8 text, one exact executable path per line; matching is case-insensitive. Blank lines and lines beginning with `#` are ignored. The file is read at startup.
- `--idle-timeout-seconds <n>`: defaults to 900. The recorder derives `idle_profile` when `GetLastInputInfo` reports at least this much idle time. Zero disables the heuristic. This is measurement instrumentation, not a new automatic-standby policy.
- `--adapter-index <n>`: selects a DXGI adapter by enumeration index. By default the adapter with the largest `DedicatedVideoMemory` is selected, with enumeration order breaking ties.
- `--node-index <n>`: DXGI node index, default 0.
- `--hold-memory-mib <n>`: touches and holds the requested allocation during recording. Default 0 (disabled).
- `--memory-cap-mib <n>`: allocation cap, default 512 MiB. Requests above the cap are rejected and the hard maximum is 2048 MiB. The `Vec<u8>` allocation is released by RAII on return and by the OS on process exit.

## Signal mapping

| Recorded signal | Source |
|---|---|
| CPU utility | PDH `\Processor Information(_Total)\% Processor Utility`, with the required initial baseline sample |
| GPU engine utilization | PDH `\GPU Engine(*)\Utilization Percentage`; raw per-engine values and their maximum are recorded |
| Commit and available RAM | `GetPerformanceInfo`, cross-checked with `GlobalMemoryStatusEx` |
| Low-memory event | `CreateMemoryResourceNotification` and `QueryMemoryResourceNotification` |
| Local/non-local GPU memory | Current-process `IDXGIAdapter3::QueryVideoMemoryInfo` for both DXGI segment groups |
| GPU budget change | Derived by comparing consecutive DXGI budget pairs; this is not presented as a DXGI event subscription |
| Foreground identity | `GetForegroundWindow`, `GetWindowThreadProcessId`, and `QueryFullProcessImageNameW` with limited query access |
| Full-screen and QUNS | `GetWindowRect`, `GetMonitorInfoW`, and `SHQueryUserNotificationState`; per-monitor DPI awareness is requested |
| Gaming evidence | Exact allowlist match plus exclusive-D3D QUNS or at least 99% of monitor width and height |
| Standby/idle | `GetLastInputInfo` and `GetTickCount64`, using the configured idle timeout |
| Power | `GetSystemPowerStatus` |

Unknown optional values remain JSON `null`, never zero. Sensor warnings are retained in each sample. A recording containing an error record is rejected for replay rather than silently treated as complete.

## DXGI process boundary

**DXGI video-memory information is per-process.** A separate `resource-engine-bench.exe` records its own process identity and VRAM, not JARVIS or another worker's VRAM. Every GPU record therefore includes `process_id` and `process_name`.

For JARVIS model-load measurement, the same `WindowsSensorSource` must be hosted inside the relevant inference worker and export the same JSONL schema, or the worker must provide equivalent DXGI samples through the versioned app/JARVIS contract. `apps/resource-engine-jarvis` supplies a worker-hosted exporter with process-identity checks and explicit `not measured:` error records. It does not automatically instrument an external `llama-server`; until the intended worker hosts the export, JARVIS VRAM remains not measured. Do not inject the bench into JARVIS and do not interpret bench-process VRAM as worker VRAM. See [RUNBOOK.md](RUNBOOK.md) for the owner procedure and current limitation.

## Replay and fixtures

Replay converts each JSONL record back into the core `SignalSample` and runs the policy core from `apps/resource-engine`. It validates schema version, sequence numbers, gaming evidence, GPU maxima, and monotonic timestamps. Summaries include every transition, the directive at that transition, action counts, and final state. No sensor is called and no directive is executed during replay.

`vendor/resource-engine` is an exact snapshot of PR #29 commit `397c18bbd0ebf69e781a47e74d7462b5688676e0`; see [VENDORED-CORE.md](VENDORED-CORE.md). It exists because this independent PR is based on `main` while #29 is unmerged. Replace it with the canonical sibling dependency after #29 is available on the target base.

`tests/fixtures/session.jsonl` is synthetic test data, not an owner measurement. Locked third-party packages and CI actions are audited in `../../docs/THIRD_PARTY.md`; no copyleft package was found in the locked metadata.
