# Resource engine core

The default feature set is a std-only Rust crate containing the deterministic policy core for the proposed resource engine. It contains no Windows sensor implementations, OS calls, IPC transport, model runtime, or unsafe code. The optional `network-adapter` feature adds a read-only mapping from `network-diagnostics`; it does not add a sensor, probing, or policy control to this crate.

## Scope

- Integer-based CPU, memory, and GPU signals with explicit unknown values.
- Proposed thresholds with enter/exit dwell hysteresis.
- `normal`, `gaming`, `pressure`, and `standby` policy states.
- Reload cooldowns; unload and pressure actions are never delayed by cooldowns.
- Transport-agnostic app/JARVIS message types at contract version 1.
- A `SensorSource` trait for future platform implementations.
- A fake sensor source and deterministic replay harness driven entirely by supplied timestamps.
- Optional `NetworkHealthAdapter`/`NetworkSignalSource` mapping for versioned gaming network health snapshots. It only reads `GamingHealthSource`; it cannot select targets, poll probes, or change network settings. Network state is not yet weighted in policy directives.

The four-state scope is intentional. Heavy-app classification is not a state in this crate; sustained CPU/GPU load changes scan and reload directives without adding another state. GPU directives default to a total budget with no invented local/non-local split. Cooldowns gate reloads only, never safety unloads.

All numerical defaults are proposed assumptions from the design, not measured performance claims. The handoff's decimal "GB" values are tentatively interpreted as binary GiB/MiB.

## Validation

Run from this directory:

```sh
cargo fmt --check
cargo test --locked
cargo test --locked --features network-adapter
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo check --locked --target x86_64-pc-windows-msvc --all-features --all-targets
```

The feature-enabled suite has 18 tests: the original 16 replay/policy tests plus two fake-backed network-adapter tests. The MSVC command is a compile-check only. It does not implement or validate a Windows sensor or live gaming probe, and it does not prove runtime, game, load, or anti-cheat compatibility. The CI workflow runs Linux tests and the MSVC target check independently; physical Windows results remain pending in the Network owner runbook.

## Replay model

`ReplayEvent` pairs one `SignalSample` with an optional `OverrideV1`. `ReplayHarness` feeds samples through `FakeSensorSource` and `PolicyEngine::step`, producing deterministic directives and transition records. Running the same events and configuration twice produces identical reports; no wall clock, randomness, thread scheduling, or OS counter is consulted.
