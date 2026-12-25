# Resource Engine JARVIS adapter

First-party adapter between the deterministic `resource-engine` contract and JARVIS Core's public `ModelManager`, `ResourcePolicy`, and cancellation APIs. It does not change Core's tool permission, confirmation, path, audit, or model-output security logic. It is a library, not an IPC service or a replacement inference runtime.

## Directive mapping

`JarvisResourceAdapter` owns the configured `ModelManager`. Register Core and specialist providers with it and route every model completion through `JarvisResourceAdapter::complete`; calling the manager directly would bypass the engine gate.

| Engine directive | Core state and residency | Adapter behavior |
|---|---|---|
| `normal` + `CoreAndSpecialists` | `ResourceState::Normal` | On-demand primary and specialist loads only when the directive permits specialists and fresh telemetry/cooldowns allow them |
| `normal` or `gaming` + `CoreOnly` | Normal or Gaming | Specialist-first synchronization; primary remains subject to Core's active budget |
| `pressure` + `Deterministic` | `ResourceState::Pressure` | Unload all tracked models, including cleanup-pending providers, and refuse every new load |
| `standby` + `Unloaded` | `ResourceState::Standby` | Unload all tracked models and refuse every new load |
| `Deterministic` or `Unloaded` in any state | Safe deterministic tier | Refuse all model loads; a later fresh directive is required before reload |

`Maintain` and `ReloadPermitted` never eagerly load a model. Reload permission only removes the adapter's residency gate; Core still enforces its own reload cooldown, projected usage, measured usage, and specialist rules. Gaming therefore unloads the specialist without unloading a compliant primary. Pressure and standby unload specialist first and then the primary through Core's existing synchronization order.

For `CancelAndUnloadAll`, the adapter cancels the supplied in-flight token and uses a fresh token for eviction so cancellation cannot prevent cleanup. This is cooperative cancellation, not proof that a provider stopped instantly. Cleanup errors remain visible and leave loads paused.

The adapter rejects unsupported contract versions, future-issued or already-invalid directives, and stale IDs. Message IDs and directive IDs remain distinct contract fields. An expired directive pauses new loads but retains the current safe residency tier and loaded models; it never reopens unrestricted Normal mode. A fresh, newer directive is required to resume.

## Budget mapping

`resource_budget` starts with Core's `ResourcePolicy` budget for the mapped state and lowers caps where the engine directive is stricter:

- Core's aggregate resident cap is retained. With Core defaults this remains **4 GiB** in Normal and Gaming and zero in Pressure/Standby.
- Private commit is the minimum of Core's cap and `max_private_commit_bytes`.
- Total VRAM is the minimum of Core's cap and `max_total_gpu_bytes`.
- When supplied, local and non-local engine caps lower Core's dedicated and shared VRAM caps respectively. If a split is absent, Core's existing split cap remains and the total cap still applies; no split is invented.
- Directives can lower but never raise Core's resident, commit, dedicated, shared, or total caps.

The local/non-local to dedicated/shared comparison is an enforcement mapping only. It does not relabel a measurement, sum shared memory across processes, or claim system-wide free VRAM.

## Worker-hosted VRAM export

`IDXGIAdapter3::QueryVideoMemoryInfo` reports the calling process. `windows_worker_exporter` therefore constructs the bench's `WindowsSensorSource` **inside the inference worker or Core provider being measured**. Calling `WorkerSensorExporter::export_next` at 1 Hz writes the existing bench JSONL schema, including DXGI local/non-local usage and budgets, process ID/name, adapter identity, and the other policy signals. The existing bench replayer can consume a complete measured file.

The exporter checks that each record's process identity matches its own process. Sensor errors, invalid records, sequence mismatches, and identity mismatches produce an error record beginning with `not measured:` and return `WorkerExportStatus::NotMeasured`. `write_not_measured` is available when sensor initialization itself fails. Unknown values are never replaced with zero, and the bench rejects a recording containing an error instead of replaying it as complete.

**Integration boundary:** this crate provides the worker-hosted exporter; it does not modify, inject into, or automatically instrument an existing external `llama-server` binary. A Rust worker/Core provider must explicitly host and call the exporter, or the native worker must provide an equivalent explicitly linked export. Running a separate exporter and labelling its values as JARVIS is forbidden. Until the intended worker's identity and export are verified, report **JARVIS local/non-local VRAM: not measured**. CPU-only configuration remains a configuration fact, not a DXGI measurement.

See [the owner runbook](../resource-engine-bench/RUNBOOK.md#5b-required-worker-vram-measurement) for the measurement and paste-back procedure.

## Verification and limits

Linux integration tests use the engine's fake sensor replay with Core's scripted providers. They cover gaming specialist eviction and reload refusal, pressure full eviction, recovery cooldown, standby load blocking, critical cancellation with successful cleanup, directive expiry, and budget-cap preservation. Worker-export tests round-trip measured JSONL through the bench replayer and verify explicit `not measured` behavior for sensor and identity failures.

No physical Windows sensor run, real model inference, owner-hardware measurement, game/anti-cheat test, authenticated IPC transport, or automatic external-worker integration is claimed. MSVC compilation is compile-only evidence. Thresholds and budgets remain proposals requiring measurement.

```bash
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked --all-targets --target x86_64-pc-windows-msvc
```
