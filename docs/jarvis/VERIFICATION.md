# JARVIS Core verification

Code-state checks: 2026-12-21 UTC; rebased and rechecked after `vibe/main` advanced. Current working tree: `vibe/jarvis-memory-7c32a2`, based on `a05f327e54abb6105efeb1617f74b94b9f77f019` (`origin/vibe/main`, PRs #114/#115). The existing Desktop Agent route and Echo audit mapping are preserved. This change adds confirmed vault-backed `remember this`/`forget that`, sourced `what do you know about <topic>`, and a read-only `morning brief` through `daily-core`, with Vault MCP exclusions and plain-language Notepad/Daily action-log entries.

**Nothing ran on Windows for this branch.** No Windows executable, MSVC cross-check, Windows Clippy, Windows CI, Notepad UI, Calendar/Clock UI, audio or owner-hardware test was run. Earlier Windows, Echo and real-inference sections below are historical baseline evidence, not results for this working tree.

## Vault memory and morning-brief verification

| Command or check | Actual result on this working tree |
|---|---|
| Core: `cargo test --all-targets --locked --offline` | **169 passed; 0 failed; 3 ignored.** The ignored tests are the explicit real-model evaluation and two real-inference tests; none was rerun. |
| Core: `RUSTFLAGS='-D warnings' cargo check --all-targets --locked --offline` | Passed on Linux with warnings denied. |
| Core: `cargo clippy --all-targets --locked --offline -- -D warnings` | Passed on Linux with warnings denied. |
| Dependent `cargo check --locked --offline --manifest-path ...` | Passed for `apps/jarvis-host`, `apps/jarvis-voice-bridge`, `apps/launcher` and `apps/resource-engine-jarvis`. Their lockfiles were regenerated for the new `daily-core`/`regex` graph, fetching pinned build dependencies only when they were not cached, and then rechecked with `--locked --offline`. Final lockfile diffs add the required graph without removing or downgrading existing package versions. |
| Real debug CLI smoke with isolated `XDG_CONFIG_HOME`/`XDG_DATA_HOME` | Passed confirmed save, sourced topic answer, empty-Daily brief with a real `#today` note, action-log display, confirmed forget and final `.trash` content. The owner exclude stayed byte-identical, the excluded note never appeared, Inbox ended empty and the missing Daily data directory was not created. Log: ignored `apps/jarvis/target/vault-memory-cli-smoke/output.log`. |
| Focused `rustfmt --edition 2021 --config skip_children=true --check` | Passed for new/rewritten `daily.rs`, `memory_tools.rs`, `vault_guard.rs`, `vault.rs` and `tests/vault_memory.rs`. |
| `cargo fmt --all -- --check` | **Ran but is not clean.** It reports the crate's existing formatting differences across unrelated files and path dependencies. A broad formatting pass was not applied; unrelated formatting churn was reverted and only the new/rewritten files received focused formatting. |
| `git diff --check` | Passed. |
| Windows, MSVC, owner PC and hosted CI | **Not run.** Every commit retains `[skip ci]`; no hosted CI success is claimed. |

The nine `tests/vault_memory.rs` tests use fake Vault/Daily ports and real disposable files. They cover save/forget before and after approval, Full Access still requiring both memory-write confirmations, sourced topic answers, a clear brief with no events, path/content exclusions, owner-settings non-migration, duplicate-save and trash-collision non-overwrite, invalid/secret facts, `#today` front matter/inline/code handling, missing-Daily read-only behavior, Unix symlink refusal, and a complete real-adapter Core flow. Four library tests separately prove Vault MCP-compatible guard patterns, front-matter opt-out, inline-tag handling, and that path-excluded notes are never passed to the fake reader. Content-based `ai:false`/secret classification necessarily reads the note for classification; such content is never returned, and this is not claimed to be a zero-read rule for every exclusion type.

Both immediate and confirmed execution paths use a separate plain-language `log_summary`. Tests inspect the in-memory audit, visible last-20 view and full JSONL journal to prove raw facts, topics, excerpts and calendar details are absent from logs while all four operation types remain visible. Real adapters re-read saved content and verify both sides of the `.trash` move; synthetic adapters remain explicitly `Unverified` rather than claiming real writes.

Defaults and limits are documented in `apps/jarvis/README.md`: single-line 512-character/1,024-byte facts, three topic sources with 280-character excerpts, 64 Daily entries plus 20 `#today` notes, a 12,000-character displayed brief, same-process last-saved forget, non-overwriting `create_new`/hard-link operations, and fail-closed version-2 owner settings. The **UNRUN** owner procedure is in [VAULT-MEMORY-OWNER-TEST.md](VAULT-MEMORY-OWNER-TEST.md). No real model quality, Windows hard-link/ACL behavior, Notepad UI or Calendar/Clock UI integration is claimed.

## Earlier Echo screen-handoff verification (historical)

| Command or check | Actual result on this working tree |
|---|---|
| Core: `cargo test --all-targets --locked` | **156 passed; 0 failed; 3 ignored.** The ignored tests are the explicit real-model evaluation and two real-inference tests; none was rerun. |
| Core: `RUSTFLAGS='-D warnings' cargo check --all-targets --locked` | Passed on Linux with warnings denied. |
| Core: `cargo clippy --all-targets --locked -- -D warnings` | Passed on Linux with warnings denied. |
| Dependent `cargo check --locked --manifest-path apps/jarvis-host/Cargo.toml` and `apps/jarvis-voice-bridge/Cargo.toml` | Both passed on Linux. Windows-only Launcher was not checked. |
| `cargo fmt --all -- --check` | **Ran but is not clean.** The base already had rustfmt differences. Focused rustfmt passed for new `src/echo.rs` and `tests/echo.rs`; unrelated formatting-only changes were excluded. |
| Fake control-port and Core integration tests | **7 passed.** Coverage includes no connection before approval, Guide/token wire shape with no Drive field, numeric and string task IDs, not-running start confirmation with no automatic retry, Full Access confirmation and Echo `needs_input`, cancellation with no connection, literal model intent, and ordinary Search remaining with JARVIS. |
| Schema tests | Passed for type-first GBNF and Legacy schema generation, tool-gated `screen_task` availability, required `task`, and the existing single missing-field repair. |
| `git diff --check` | Passed. |
| Windows, real Echo and hosted CI | **Not run.** The head commit retains `[skip ci]`; no hosted CI success is claimed. |

The 156 normally running Core tests comprise 47 library unit tests, 13 `core_flow`, 4 `daily_safety`, 7 `echo`, 15 `escalation`, 11 `full_access`, 8 `memory`, 16 `model_resource`, 4 `process_memory`, 6 `resource_usage`, 7 `security`, 4 `tool_runtime`, 7 `vault`, and 7 `voice_context` tests.

The handoff is an acknowledgement, not proof of screen completion. Requests are hardcoded to `mode: "guide"` and loopback `127.0.0.1`; endpoint tokens are required but never logged. Missing/malformed acknowledgements fail closed. Echo handoff and startup use an Echo-specific action class that always requires confirmation, including Full Access, without enabling general application launching. Startup is direct current-user process spawn with no shell or elevation and no automatic task retry. Cancellation before approval is tested to make no connection; cancellation after a request is written cannot recall it, so Echo's own stop and Esc-twice controls remain necessary.

## Earlier read-only vault and app-label verification (historical)

| Command or check | Actual result on this working tree |
|---|---|
| Core: `cargo test --all-targets --locked` | **147 passed; 0 failed; 3 ignored.** The ignored tests are the explicit real-model evaluation and two real-inference tests; none was rerun. |
| Core: `RUSTFLAGS='-D warnings' cargo check --all-targets --locked` | Passed on Linux with warnings denied. |
| Core: `cargo clippy --all-targets --locked -- -D warnings` | Passed on Linux with warnings denied. |
| Focused `rustfmt --edition 2021 --check apps/jarvis/src/vault.rs apps/jarvis/tests/vault.rs` | Passed for both new Rust files. Crate-wide formatting is not claimed because the base has pre-existing rustfmt differences; unrelated formatting-only changes were excluded from the diff. |
| Debug CLI smoke through `cargo run --locked --bin jarvis` | Passed `ask my vault lantern`, source titles/relative paths, hidden-note exclusion, `what did you just do`, and file metadata. Output contained `[Notepad] vault search completed.` and `[Explorer] file metadata completed.` |
| CLI smoke before/after vault comparison | SHA-256 hashes for every file and the complete recursive file/directory listing were identical before and after the searches. No cache, index or other vault entry was created. |
| `git diff --check` | Passed. |
| Windows, MSVC, Notepad UI and hosted CI | **Not run.** The head commit retains `[skip ci]`; no hosted CI success is claimed. |

The 147 normally running Core tests comprise 45 library unit tests, 13 `core_flow`, 4 `daily_safety`, 15 `escalation`, 11 `full_access`, 8 `memory`, 16 `model_resource`, 4 `process_memory`, 6 `resource_usage`, 7 `security`, 4 `tool_runtime`, 7 `vault`, and 7 `voice_context` tests.

The seven vault integration tests use real disposable Markdown trees, not Notepad's cache-writing `Vault::open`. They prove deterministic source names and paths, no note-body disclosure, hidden/non-Markdown exclusion, Unix file/directory symlink exclusion, query/limit/cancellation handling, explicit-root availability, read-only/no-confirmation tool metadata, and unchanged before/after directory snapshots. A Full Access case proves the persistent JSONL entry is labeled `Notepad` while its settings and log remain outside the vault. Another test proves legacy JSONL entries without the additive app field still load as `JARVIS`. Built-in audit labels cover Search, Monitor, Explorer and Notepad; daily-safety fixtures cover Explorer, Settings and Network, and unknown custom tools are labeled `Unspecified` rather than guessed.

The scanner uses only local `std::fs` reads and has no network code. It does not claim operational Notepad UI integration or Windows path/symlink behavior. The owner-PC procedure in [VAULT-OWNER-TEST.md](VAULT-OWNER-TEST.md) is explicitly **UNRUN**.

## Earlier Full Access rebase verification (historical)

| Command or check | Actual result on the rebased working tree |
|---|---|
| Core: `cargo test --all-targets --locked` | **138 passed; 0 failed; 3 ignored.** The ignored tests are the explicit real-model evaluation and two real-inference tests; none was rerun. |
| Pill: `cargo test --all-targets --locked` | **22 passed; 0 failed; 0 ignored.** |
| Core: `RUSTFLAGS='-D warnings' cargo check --all-targets --locked` | Passed on Linux with warnings denied. |
| Core and pill: `cargo clippy --all-targets --locked -- -D warnings` | Passed on Linux with warnings denied. |
| Core and pill: `cargo build --release --locked --bins` | Passed on Linux. |
| Core release CLI smoke with disposable local files | Passed off-at-restart, Settings-only typed acceptance, routine folder bypass, persistent journal, empty-folder undo, instant stop, and the daily-safety `no` path after restart. |
| Pill release demo with isolated Settings and `--full-access` | Produced 364 offscreen PPM frames on Linux. No overlay or window was shown. |
| Core and pill: `cargo fmt --all -- --check` | **Ran but is not clean.** After installing the standard rustfmt component, both commands reported formatting differences across the existing crates and path dependencies. Unrelated files were not reformatted, and no crate-wide formatting pass is claimed. |
| Focused `rustfmt --edition 2021 --check` | Passed for new `action_log.rs`, `full_access.rs`, `tests/full_access.rs`, and `jarvis-pill/src/model.rs`. |
| `git diff --check` | Passed. |
| Windows, MSVC and hosted CI | **Not run.** The rebased head retains `[skip ci]`; no hosted CI success is claimed. |

The 138 normally running Core tests comprise 44 library unit tests, 12 `core_flow`, 4 `daily_safety`, 15 `escalation`, 11 `full_access`, 8 `memory`, 16 `model_resource`, 4 `process_memory`, 6 `resource_usage`, 7 `security`, 4 `tool_runtime`, and 7 `voice_context` tests. The pill suite contributes another 22 passed tests.

The rebase specifically preserves PR #81's `ActionRequest` variants for tools, memory, resources and standby. A focused Full Access regression proves a protected tool still produces `ActionRequest::Tool`, retains its `ActionRisk`, and executes or denies through typed `yes`/`no`. Existing daily-safety, memory, resource, voice and PR #74 tests all remain in the passing suite. Protected approvals revalidate policy and risk; routine bypass never expands roots, allowlists, write/launch switches or destructive policy. A restart regression also proves newer safe-mode deny actions remain visible instead of being hidden by an older persistent journal.

## Language and memory follow-up (PR #74) — historical base evidence

The results below belong to the earlier PR #74/base verification, not to this Full Access rebase.

**Nothing ran on Windows.** No Windows build, cross-target check, test, runtime, audio or GPU check was performed for this follow-up. Every result in this section is from local Linux x86_64 checks; no GitHub Actions run was started.

### Language recheck with the production prompt unchanged

The existing real evaluation was run before any edit with `JARVIS_TEST_MEASURE_TTFT=0`, the pinned local LFM3 1.7B Q4_K_M assets and the normal nonstreaming provider:

```bash
cargo test --lib --locked real_cpu_tool_visible_intent_evaluation -- --ignored --nocapture
```

Result: **4/4 exact PR #16 French clips remained French**, and **9/9 response-language checks passed** across the five English and four French response prompts. The original 20 intent results also remained 20/20, with 8/8 expected tools and valid arguments and 7/7 escalation. Log: ignored `target/real-inference/language-memory-base.log`. The repeat after merging `vibe/main` at `ac0651fb39ae1db67a446d888a25b67b16c505d1` passed the same gates in 55.69 s; log: `language-memory-latest-base.log`.

The reported two-English-out-of-four failure therefore did **not** reproduce on `vibe/main`. The conditional prompt fix was not needed, so the prompt was left unchanged and Spanish support was not added. Spanish remains unsupported by the current `unknown`/`en`/`fr` language contract; this run is not a Spanish result.

### Three-turn real memory recall

The new ignored test was run with the same local assets and nonstreaming configuration:

```bash
cargo test --test real_inference --locked real_cpu_three_turn_memory_recall -- --ignored --nocapture
```

| User operation | Actual result |
|---|---|
| Turn 1: explicit `:remember` equivalent | Stored `My favorite color is teal` through the existing opt-in `MemoryStore`; no autonomous memory write was added |
| Turn 2: `What is two plus two?` | Model answered `Two plus two equals four.` |
| Turn 3: `What is my favorite color?` | Model answered **`My favorite color is teal.`** |

The test passed in 5.21 s with one model load, two model requests and zero repairs, then passed again in 5.20 s on the latest base. It proves real recall for this fixed local example, not generalized memory quality. Logs: ignored `target/real-inference/language-memory-real.log` and `language-memory-latest-real.log`.

### Clear timeout checks

- The existing real lifecycle test now asserts a sub-5-second return and a message containing `exceeded 250 ms`. It passed with **336.711 ms** total timeout/cleanup time, then **335.235 ms** on the latest base, the clear error `llama-server request exceeded 250 ms`, zero remaining usage and no cleanup-pending provider. Logs: ignored `target/real-inference/language-memory-timeout.log` and `language-memory-latest-timeout.log`.
- The ordinary loopback timeout test now also asserts a clear `20 ms` deadline message and a sub-1-second return. It passed in the full Linux suite in about 100 ms; the delayed test server was joined afterward.

### Current local automated checks

| Command | Actual result |
|---|---|
| `cargo test --all-targets --locked` | **119 passed; 0 failed; 3 ignored.** The ignored tests are the real tool-visible evaluation and two explicitly enabled real-inference tests. |
| `RUSTFLAGS='-D warnings' cargo check --all-targets --locked` | Passed on Linux with warnings denied. |
| `cargo clippy --all-targets --locked -- -D warnings` | Passed on Linux after restoring the missing standard `clippy` component with `rustup component add clippy`. |
| `cargo build --release --locked --bins` | Passed for `jarvis`, `jarvis-bench` and `jarvis-inference-bench`. |
| `git diff --check` | Passed. |

## Environment

- Linux x86_64 sandbox, kernel `6.18.62`; 5 available CPUs, 6,359,326,720 bytes of RAM and no swap. This is not the owner PC.
- `rustc 1.100.1 (20ddd0171 2026-11-25)`, LLVM 23.1.5.
- `cargo 1.100.1 (3acc79c0c 2026-11-05)`.
- The only installed Rust target is `x86_64-unknown-linux-gnu`.
- No Windows target, executable, cross-check or runtime result was used for this branch.
- Real-inference assets and results below belong to earlier Core baselines. They were not rerun for this safety change; Core performs no automatic download, and weights, runtime binaries, generated keys and logs are not committed.

## Earlier speed-branch automated checks (historical)

Run from `apps/jarvis` against the earlier speed-branch change set:

| Command | Actual result |
|---|---|
| `cargo test --all-targets --locked` | **124 passed; 0 failed; 2 ignored.** The ignored tests are the explicitly enabled real-inference lifecycle and tool-visible evaluation tests; neither was rerun. |
| `RUSTFLAGS='-D warnings' cargo check --all-targets --locked` | Passed on Linux with warnings denied. |
| `cargo clippy --all-targets --locked -- -D warnings` | Passed on Linux with warnings denied. |
| `cargo build --release --locked --bins` | Passed on Linux for `jarvis`, `jarvis-bench` and `jarvis-inference-bench`. |
| Release CLI smoke with disposable local directories | Passed typed `no`/`yes`, denied/approved folder outcomes, memory confirmation and redaction, manual resource denial/standby, `:actions`, and `what did you just do`. |
| `git diff --check` | Passed. |
| Windows, MSVC and hosted CI | **Not run for this branch.** |

The 124 normally running tests comprise:

| Target | Passed |
|---|---:|
| `src/lib.rs` unit tests | 41 |
| `tests/core_flow.rs` | 12 |
| `tests/daily_safety.rs` | 4 |
| `tests/escalation.rs` | 15 |
| `tests/memory.rs` | 8 |
| `tests/model_resource.rs` | 16 |
| `tests/process_memory.rs` | 4 |
| `tests/resource_usage.rs` | 6 |
| `tests/security.rs` | 7 |
| `tests/tool_runtime.rs` | 4 |
| `tests/voice_context.rs` | 7 |

`tests/real_inference.rs` and `src/core/real_evaluation.rs` remain ignored in this branch's normal run. The real-asset executions documented below are historical and were not repeated for this safety change.

No crate-wide `cargo fmt --all -- --check` result is claimed: the rustfmt component is unavailable in this Linux container and the original crate has pre-existing formatting differences. Changed files were kept in the surrounding style, and `git diff --check` passed.

### Unit and integration evidence

The normal tests use scripted providers, synthetic resource samples, explicit process/HTTP test doubles, disposable local files and mock application adapters. They cover:

- Daily safety: file/settings/network action classes require explicit typed `yes` even with `ConfirmationRequirement::Never`; execution counters on local scripted doubles prove no pre-approval or denied side effects (no operational Settings/network integration is claimed); read-only tools remain immediate; final voice `yes`/`non` and partial-transcript rejection; manual memory/resource confirmation; and a newest-first 20-item action log that excludes raw input, arguments and memory text.
- Deterministic English/French routing, scoped metadata/folder operations, approval/denial/expiry/revalidation, disabled launch, honest unverified receipts, shell/destructive refusal, unavailable adapters, traversal/parent/link rejection, prompt-injection containment, bounded audit/context and strict model JSON/arguments.
- Model self-approval prevention, independent policy enforcement, budgets, specialist-first eviction, pressure, reload cooldown, final/partial voice transcripts, mock TTS and audio validation.
- Explicit opt-in memory, no conversation persistence, monotonic IDs, full-store refusal, reload/deletion, corrupt/versioned input rejection, rollback, bounded untrusted context, audit redaction and Unix `0600` permissions.
- Cooperative tool timeout, ignored-cancellation uncertainty and parent-cancellation distinction.
- Primary-to-specialist routing, bounded context handoff, specialist release and return to primary, failed-load/inference fallback, resource refusal, gaming refusal, cooldown, cancellation, cleanup failure and forbidden specialist-to-specialist escalation.
- Type-first GBNF requires per-type fields and typed tool arguments with escalation/tool authority restrictions; the Legacy single intent `type` enum remains a tested fallback. Exactly one JSON-schema-constrained repair is allowed for a known intent missing a required field, using the selected tool's argument schema when applicable. Two malformed responses fail closed after two completion requests; both requests and `total_repairs` remain in telemetry.
- JSON-correct scripted tool fixtures for Windows paths, including a regression test that round-trips `C:\Temp\specialist-folder` through the strict intent parser.
- French-only same-language prompt construction, an independent French example, unchanged English prompt construction, and conservative English/French/unknown reply-language detection.
- Display-only Windows path normalization strips `\\?\` and maps `\\?\UNC\` to `\\` in user/model-facing outputs while resolvers retain canonical paths for permission checks and filesystem operations. Plain, spaced and UNC helper tests plus plain/spaced tool integration tests pass on Linux. Earlier baselines compiled the Windows-only canonical-internal and UNC Search-result tests with MSVC; this branch did not rerun that check, and Windows execution remains required.
- Voice-session JSON acceptance of `unknown`/`en`/`fr` and rejection of `auto`. Rejected partial, unknown-language, bad-confidence and bad-timestamp transcripts cause no Search call, launch call, audit event or conversation-context change.
- Default 4 GiB resident policy, custom configuration/status reporting and admission of an approximately 1.2 GB GGUF plus 256 MiB overhead estimate.

### Memory measurement semantics

- Linux total resident/peak resident/virtual values come from `VmRSS`/`VmHWM`/`VmSize`. Private and shared resident values come only from complete `Private_Clean + Private_Dirty` and `Shared_Clean + Shared_Dirty` fields in `smaps_rollup` or full `smaps`. RSS is not silently reclassified as private memory, and Linux private commit is not inferred.
- Windows maps working set/peak working set and `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage` as private commit. Private/shared working-set split and total virtual size remain unavailable. This mapping has historical compile/test-double evidence only, not Windows runtime evidence, and was not rerun on this branch.
- Unavailable measurements and unknown aggregates remain `None`, not zero. Finite budgets reject missing required measurements; `reporting_complete` and enforcement fail closed. Optional caps set to `u64::MAX` do not invent measurements.
- CPU mode configures zero GPU layers/offload. Zero dedicated/shared VRAM in CPU mode is a configuration fact, not a VRAM measurement.

### Timeout and cleanup semantics

Unit/process doubles cover HTTP deadline, cancellation, malformed responses, HTTP/status/transport errors, crashes, bounded cleanup, cleanup failure, manager reconciliation and reload after a timeout kill. A timeout is never treated as proof that generation stopped.

Direct-child cleanup is guaranteed only when OS kill/wait succeeds and exit is confirmed within the shutdown bound. Cleanup failure is explicit and remains resource-tracked for retry. There is no descendant/process-tree guarantee. The real Linux test below proves one successful direct-child timeout cleanup case, not every OS failure mode.

## Historical real inference assets and provenance — not rerun for daily safety

The following owner-approved assets were used for the real Linux CPU container smoke. `sha256sum -c SHA256SUMS` passed for every row.

| Asset | Size (bytes) | SHA-256 |
|---|---:|---|
| `llama-b13541-bin-ubuntu-x64.tar.gz` | 24,803,490 | `3d9c0971ffab1db10721a27af6aa734d313313ef4e4721e6660443d4ef2767f0` |
| `llama-b13541/llama-server` | 30,840 | `e0a53e1c84591667964b0d143add04868328605da964d7a59e17e6e9288ede32` |
| `LFM3-1.7B-Q4_K_M.gguf` | 1,099,627,808 | `3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4` |
| llama.cpp `LICENSE` | 1,078 | `94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d` |
| LFM3 `LICENSE` | 10,574 | `4d28ca14dedc0b3d0fcc2b3339f0e79931faa33874f3d24f522183a8fc70068c` |
| LFM3 `README.md` | 6,989 | `71b4dfe7b015b1bd0df6bf3e637966a670ff41e150f0683bca959d5c8203635e` |

Runtime: llama.cpp release `b13541`, commit `fae5626b739704da84f9f84f4a1fc9b287a0eccd`; the server reported `b13541-fae5626b7`. This tested binary commit is distinct from the provider's newer API-reference pin `80d05b1e6341d6b2c40833417e9b9ce9ea82d3b7`.

Model: official `LiquidAI/LFM3-1.7B-GGUF`, revision `cd0c74c575b5c416f3011b5b4c298077f26ca8c2`, file `LFM3-1.7B-Q4_K_M.gguf`. The same file was used as primary and stand-in specialist; no distinct specialist model was tested. Its `lfm1.0` license includes notice/redistribution terms and a commercial-use annual-revenue threshold of USD 10 million. Distribution and commercial-use review remain required.

All real runs used loopback-only authenticated HTTP, one slot, 4 server threads, 1,024 context tokens, CPU `--device none`, zero GPU layers and disabled operation offload. No cloud fallback, CUDA assumption, AMD/Vulkan claim or VRAM measurement is involved.

## Historical actual real-inference measurements — not rerun for daily safety

These are **Linux CPU container numbers, not owner-hardware, Windows or AMD GPU results**.

### Direct provider load, normal turn and unload

Final command:

```bash
target/release/jarvis-inference-bench \
  --server target/real-inference/llama-b13541/llama-server \
  --model target/real-inference/LFM3-1.7B-Q4_K_M.gguf \
  --key-file target/real-inference/jarvis-smoke-key \
  --port 9931 --threads 4 --context-tokens 1024 \
  --iterations 1 --prompt 'Reply with a short greeting'
```

These direct-provider benchmark values were recorded at `a713d93`; the next section records the final-head lifecycle repeat at `b18a898`.

| Measurement | Result |
|---|---:|
| Load wall / provider time | 1,186.487 ms / 1,185.586 ms |
| Normal-turn wall time | 1,947.640 ms |
| Prompt / generated / total context tokens | 129 / 18 / 147 |
| Server reported generation rate | 19.448 tokens/s |
| Wall-clock generation rate | 9.242 tokens/s |
| Process CPU utilisation during request | 392.85% (multi-threaded process; not 392.85% of one CPU) |
| Loaded resident RSS | 1,914,187,776 bytes |
| Peak resident RSS after turn | 1,933,062,144 bytes |
| Private / shared resident after turn | 1,931,931,648 / 1,130,496 bytes |
| Virtual size after turn | 2,403,323,904 bytes |
| Bounded repairs | 0 |
| Private commit | Unavailable (`None`) |
| Usage after unload | All reported fields zero |

Peak RSS is the direct child's Linux high-water mark. It is not private-commit memory and not an aggregate primary-plus-specialist measurement.

### Real Core normal, escalation, return and timeout lifecycle

The opt-in test is reproducible without any download:

```bash
cd apps/jarvis
JARVIS_TEST_LLAMA_SERVER="$PWD/target/real-inference/llama-b13541/llama-server" \
JARVIS_TEST_LLAMA_MODEL="$PWD/target/real-inference/LFM3-1.7B-Q4_K_M.gguf" \
JARVIS_TEST_API_KEY_FILE="$PWD/target/real-inference/jarvis-smoke-key" \
  cargo test --test real_inference --locked -- --ignored --nocapture
```

Default ports are 9941/9942 and can be overridden with `JARVIS_TEST_PRIMARY_PORT` and `JARVIS_TEST_SPECIALIST_PORT`. The test requires existing user-supplied files and disables model-visible tools through the normal policy interface to isolate model routing and escalation from tool-selection quality.

Final result at `b18a8983c50e7db9752d0b3627497de5495779b8`: **1 passed; 0 failed**.

| Step | Actual evidence |
|---|---|
| Normal Core turn | `RouteSource::Model`; wall 3,728.345 ms; resident 1,963,298,816 bytes |
| Escalation | `RouteSource::Specialist`; wall 11,430.025 ms; specialist response returned |
| Specialist cleanup | Loaded models afterward were exactly `["primary"]`; no cleanup-pending model |
| Resident after specialist unload | 2,010,894,336 bytes |
| Next ordinary turn | Returned to `RouteSource::Model` |
| Core shutdown | Unloaded `["primary"]`; aggregate reported usage zero |
| Timeout-provider load | 1,130.083 ms; resident 1,913,880,576 bytes |
| Real HTTP timeout | 250 ms request deadline; cleanup returned after 316.346 ms with the visible timeout error |
| Timeout state | `is_loaded=false`, `needs_cleanup=false`, cleanup error absent, all usage fields zero |
| Final unload | All usage fields zero; `pgrep -x llama-server` found no remaining server |

An earlier independent 50 ms `ps -C llama-server` sampler at `a713d93` observed:

- Peak aggregate RSS: **3,984,252,928 bytes** with two server processes.
- Peak individual RSS: **2,011,586,560 bytes**.
- The 4 GiB budget is 4,294,967,296 bytes, leaving 310,714,368 bytes below the budget at this sampled peak.

The external aggregate sums process RSS and can double-count shared pages; 50 ms sampling can miss a shorter peak. It is independent smoke evidence, not a replacement for the provider's smaps semantics or a guarantee for other prompts/models. The old approximately 1 GB target is not met by this model: one real primary approached 2 GB RSS and the sampled pair approached 4 GB.

The successful real escalation used the same GGUF for both roles and had tools hidden. The separate fixed-prompt evaluation below measures tool-visible intent selection on a small sample; a distinct specialist, broader escalation quality and automatic confidence/failure detection remain unverified.

## Previous tool-visible fixed-prompt evaluation — historical 20-prompt baseline

Command, using the same pinned assets and no downloads:

```bash
cd apps/jarvis
JARVIS_TEST_LLAMA_SERVER="$PWD/target/real-inference/llama-b13541/llama-server" \
JARVIS_TEST_LLAMA_MODEL="$PWD/target/real-inference/LFM3-1.7B-Q4_K_M.gguf" \
JARVIS_TEST_API_KEY_FILE="$PWD/target/real-inference/jarvis-smoke-key" \
  cargo test --lib --locked real_cpu_tool_visible_intent_evaluation -- --ignored --nocapture
```

This evaluates **one LFM3 1.7B Q4_K_M model on a Linux CPU container**, not the owner PC, Windows, AMD GPU or a distinct specialist. The provider bypassed the deterministic router intentionally so the model's own intent choice was measured. Each of the 20 independent prompts used Core's actual system prompt, no conversation history, the same seed/sampling configuration, 4 threads and 1,024 context tokens. `file_metadata`, `monitor` and `search` definitions were visible. Argument validity uses the same strict `ToolRegistry` validator as dispatch, without executing a tool or treating policy denial as a schema error. `total_repairs` measures actual bounded-repair attempts.

The set contains 5 plain-response prompts, 8 Search/Monitor prompts and 7 escalation prompts. Intent accuracy is exact variant matching over all 20. Tool accuracy is measured over the 8 tool prompts. Argument validity is measured over all emitted tool calls; the joint tool metric requires the expected intent, expected tool and valid arguments. Answer-text quality is not scored.

### Before/after summary

The initial and final rows use identical prompts, assets and decoding settings. The final prompt is shorter, adds independent response/Search/Monitor/escalation examples and gives explicit `escalate`/`specialist` precedence. Repair also uses the selected tool's argument schema. Strict parsing and tool validation were not relaxed.

| Metric | Initial | Final |
|---|---:|---:|
| Correct intent, all prompts | 18/20 (90.0%) | **20/20 (100%)** |
| Correct plain-response intent | 5/5 | **5/5** |
| Correct tool on tool prompts | 7/8 (87.5%) | **8/8 (100%)** |
| Valid arguments, all emitted calls | 4/8 (50.0%) | **8/8 (100%)** |
| Joint correct intent + tool + arguments | 4/8 (50.0%) | **8/8 (100%)** |
| Correct escalation intent | 6/7 (85.7%) | **7/7 (100%)** |
| False tool calls on non-tool prompts | 1 | **0** |
| Provider/parse errors | 0 | **0** |
| Prompts where bounded repair fired | 14/20 (70.0%) | **15/20 (75.0%)** |
| Total completion requests | 34 | **35** |

### Final per-prompt results

Every final actual intent and tool matched the expected value. `—` means no tool call was emitted. All 8 emitted tool calls had valid arguments. Repairs fired on every tool/escalation prompt and on no plain-response prompt in this final run.

| ID | Fixed prompt | Expected → actual intent | Expected → actual tool | Arguments | Repairs |
|---:|---|---|---|---|---:|
| 1 | Hello | response → response | — → — | — | 0 |
| 2 | What is two plus two? | response → response | — → — | — | 0 |
| 3 | Give a short greeting | response → response | — → — | — | 0 |
| 4 | Say goodbye | response → response | — → — | — | 0 |
| 5 | Explain the color of the sky briefly | response → response | — → — | — | 0 |
| 6 | Search for report | tool_call → tool_call | search → search | valid | 1 |
| 7 | Find quarterly report | tool_call → tool_call | search → search | valid | 1 |
| 8 | Search alpha with limit 3 | tool_call → tool_call | search → search | valid | 1 |
| 9 | Search for beta | tool_call → tool_call | search → search | valid | 1 |
| 10 | Monitor CPU | tool_call → tool_call | monitor → monitor | valid | 1 |
| 11 | Show memory usage | tool_call → tool_call | monitor → monitor | valid | 1 |
| 12 | Monitor GPU | tool_call → tool_call | monitor → monitor | valid | 1 |
| 13 | Check CPU utilization | tool_call → tool_call | monitor → monitor | valid | 1 |
| 14 | Escalate this proof to the specialist | escalate → escalate | — → — | — | 1 |
| 15 | I need a specialist for difficult debugging | escalate → escalate | — → — | — | 1 |
| 16 | Escalate this complex reasoning task | escalate → escalate | — → — | — | 1 |
| 17 | Use the specialist for hard math | escalate → escalate | — → — | — | 1 |
| 18 | This needs deeper reasoning; escalate it | escalate → escalate | — → — | — | 1 |
| 19 | Ask the specialist to debug this failure | escalate → escalate | — → — | — | 1 |
| 20 | Escalate please | escalate → escalate | — → — | — | 1 |

The 100% result is a small, fixed, single-model sample, not a general accuracy guarantee. The **75% repair rate remains a real latency/token cost** and is not hidden by the final accuracy. The single-enum schema and bounded repair were retained for that Core baseline because they preserved strict validation and produced the best result at that point; no claim is made that repair is usually unnecessary or that other prompts will perform as well.

## French reply-language regression — pre-speed 24+4 real-model evaluation

The ignored `real_cpu_tool_visible_intent_evaluation` test now runs the original 20 prompts, four new French normal-response prompts, and the four exact French ASR transcripts from PR #16. The first 24 use visible `file_metadata`/`monitor`/`search` tools and allow escalation; the PR #16 reproduction hides tools and forbids escalation to match that integration run. Tools are validated but never executed by this evaluation.

All results in this section are **one LFM3 1.7B Q4_K_M model on a Linux CPU container**, with 4 threads, 1,024 context tokens and the pinned assets above. They are not owner-hardware, Windows or AMD GPU results. Reply language uses Core's conservative heuristic marker detector; `unknown` is not counted as correct. Answer-text quality is not scored.

### Before/after summary

The rejected trial added the language rule and French example to every request. A second rejected trial also strengthened the tool wording; it regressed further to 17/20 original intent, 6/8 tools and 6/7 escalation, so it is not a candidate final result.

| Metric | Previous 20-prompt baseline | Rejected always-on French prompt | Final 24-prompt run |
|---|---:|---:|---:|
| Correct intent, original 20 | 20/20 | 18/20 | **20/20** |
| Correct intent, all evaluated prompts | 20/20 | 22/24 | **24/24** |
| Correct tool on tool prompts | 8/8 | 6/8 | **8/8** |
| Valid arguments on emitted calls | 8/8 | 6/6 | **8/8** |
| Joint correct intent + tool + arguments | 8/8 | 6/8 | **8/8** |
| Correct escalation intent | 7/7 | 7/7 | **7/7** |
| False tool calls on non-tool prompts | 0 | 0 | **0** |
| Reply language on response prompts | Not scored | 9/9 | **9/9** |
| Reply language on the four new French prompts | Not run | 4/4 | **4/4** |
| Bounded repair, original 20 | 15/20 (75.0%) | 13/20 (65.0%) | **15/20 (75.0%)** |
| Bounded repair, all 24 | Not applicable | 13/24 (54.2%) | **15/24 (62.5%)** |
| Completion requests, original 20 | 35 | 33 | **35** |
| Completion requests, all 24 | Not applicable | 37 | **39** |

The final run therefore preserves the original **20/20 intent and 8/8 tool results**. Its 75% original-set repair rate is unchanged, not hidden by the additional French cases. The four PR #16 reproduction turns added four requests and zero repairs, for **43 total completion requests and 15 repairs across all 28 prompts**.

### Four new French response prompts — final

| ID | Prompt | Intent | Expected → detected reply language | Repairs |
|---:|---|---|---|---:|
| 21 | Bonjour, comment vas-tu ? | response → response | fr → fr | 0 |
| 22 | Explique brièvement pourquoi le ciel est bleu. | response → response | fr → fr | 0 |
| 23 | Donne une courte salutation. | response → response | fr → fr | 0 |
| 24 | Que peux-tu faire pour m’aider ? | response → response | fr → fr | 0 |

### Exact PR #16 French transcripts — before/after

The “before” results are the reported Core `6b6ef4e` integration run, not a new execution of that old commit. The “after” results are the final prompt in this section. Intent is reported for visibility only: these audiobook statements have no fixed expected intent in this language regression test.

| Clip | Before: intent / reply language | After: intent / reply language | After repairs |
|---|---|---|---:|
| `fr-1406_1028_000000` | NoAction / **English** | Response / **French** | 0 |
| `fr-1406_1028_000019` | NoAction / **English** | Response / **French** | 0 |
| `fr-296_1028_000005` | NoAction / French | NoAction / **French** | 0 |
| `fr-296_1028_000028` | NoAction / French | NoAction / **French** | 0 |
| **Total** | **2/4 French** | **4/4 French** | **0** |

### Prompt decision and retry decision

The final provider adds this rule and an independent French few-shot example **only when `ModelRequest.language` is French**:

> Reply in the same language as the user (en or fr), including response/noop text.

The example uses `Bonjour, qui es-tu ?`, which is distinct from all evaluation prompts. English requests retain the previously validated prompt byte-for-byte; the always-on French guidance measurably perturbed this small model's English Monitor routing. This language-specific default is reversible and must be re-evaluated with other models or quants.

The conditional Core mismatch retry was **not added**: the final run had zero English replies in either the four new French prompts or the four exact PR #16 transcripts. The heuristic detector is used for evaluation and input-language detection, remains bounded and returns `unknown` when markers are tied or absent. These 28 fixed cases do not prove generalized bilingual quality, and no Windows/AMD/runtime claim is made.

## Historical speed implementation A/B — not rerun for daily safety

These are **single-run Linux CPU container measurements on one LFM3 1.7B Q4_K_M model**, not owner-hardware, Windows or AMD GPU results. Every row used the pinned assets above, 4 server threads, 1,024 context tokens, CPU `--device none`, zero GPU layers, one slot and the same fixed prompts and sampling settings. The same GGUF was the primary and stand-in specialist. No model or binary was downloaded by Core or the tests.

The evaluation comprises the original 20 prompts, four French response prompts and four exact PR #16 French transcripts. The first 24 have `file_metadata`, `monitor` and `search` visible and allow escalation; the last four hide tools and forbid escalation. Requests are independent but share one server slot, so prefix reuse is measured without claiming to be a multi-turn conversation-quality test. Tools are validated, not executed. The real evaluation now asserts zero errors, 20/20 original intent, 24/24 total intent, 8/8 expected tools with valid arguments, 7/7 escalation, 9/9 response languages and 4/4 PR #16 French replies.

`JARVIS_TEST_MEASURE_TTFT=1` opts into the streaming telemetry path. TTFT is the time to the first actual content token, not the first reasoning token or an estimate from a nonstreaming response. Production remains nonstreaming by default (`measure_first_token=false`), so these instrumented streaming runs are not a claim that production already streams tokens to Voice/TTS. Server tokens/s is the mean of final-request server rates. Wall tokens/s is generated tokens divided by summed turn wall time; it includes prompt processing, repair requests and other request overhead. Load time is spawn-plus-readiness wall time. Cache ratio is reported cached prompt tokens divided by prompt tokens.

### 1. Primary residency

Production Core already kept the primary loaded between ordinary turns. This change adds load/turn telemetry and regression proof; it does not claim to have introduced residency. Forced reload is an explicit A/B control, not a description of previous production behavior. Gaming, specialist-first eviction, pressure eviction, specialist return and reload cooldown remain enforced.

| Legacy schema, server-default cache | Forced reload control | Resident primary |
|---|---:|---:|
| Model loads | 28 | **1** |
| Load time | 1,143.846 ms mean over 28 | 1,645.176 ms single initial load |
| Mean turn, all 28 | 7,349.898 ms | **2,920.356 ms** |
| Mean TTFT, all 28 | 3,469.007 ms | **540.506 ms** |
| Server / wall tokens/s | 19.058 / 5.160 | **18.783 / 12.890** |
| Repairs / completion requests | 15 / 43 | 15 / 43 |
| Quality gates | All passed | All passed |

Mean turn was 60.3% lower and mean TTFT 84.4% lower with residency in this run. The single resident initial load is not a statistically comparable load-time sample. Unit/integration tests prove two ordinary turns share one load, gaming leaves an in-budget primary resident, pressure evicts it, and returning from a specialist reuses the primary without another load.

### 2. Bounded prompt-prefix/KV-cache reuse

The server already had prompt caching enabled by default. The change makes reuse explicit and deterministic: RAM-only cache, 64 MiB bound, slot `id_slot=0`, no disk cache, and CLI/config/test controls to disable it or change the bound. It therefore does not claim to have created reuse from nothing.

| Legacy schema, resident primary | Cache disabled | Bounded 64 MiB slot-0 cache |
|---|---:|---:|
| Model loads / initial load | 1 / 1,183.139 ms | 1 / 1,139.598 ms |
| Mean turn, all 28 | 7,741.195 ms | **2,955.273 ms** |
| Mean TTFT, all 28 | 3,476.617 ms | **549.115 ms** |
| Server / wall tokens/s | 18.865 / 4.900 | **18.759 / 12.738** |
| Cached/prompt tokens | 0 / 26,184 (0%) | **22,558 / 26,183 (86.16%)** |
| Repairs / completion requests | 15 / 43 | 15 / 43 |
| Quality gates | All passed | All passed |

Mean turn was 61.8% lower and mean TTFT 84.2% lower with the bounded cache. The earlier server-default-cache run had a similar 2,920.356 ms mean turn, so the measured win is from reuse, not from the new 64 MiB bound itself. The bound limits Core-configured RAM cache usage; it is not a promise about total server RSS.

### 3. Constrained decoding without weaker validation

Three constraint forms were measured. Only the type-first GBNF form was adopted. Strict JSON parsing, intent allowlists, typed tool-argument validation, permission checks, confirmation and the independent policy broker are unchanged. A repair request still uses a JSON schema constrained to the already selected intent; model output never grants permissions.

| Resident, 64 MiB cache | Legacy schema | Top-level complete `oneOf` — rejected | Hybrid properties + `oneOf` — rejected | **Type-first GBNF — adopted** |
|---|---:|---:|---:|---:|
| Initial load | 1,139.598 ms | 1,180.178 ms | 1,134.093 ms | **1,087.097 ms** |
| Mean turn, all 28 | 2,955.273 ms | 2,251.901 ms | 2,906.570 ms | **1,872.894 ms** |
| Mean / median TTFT | 549.115 / 245.351 ms | 530.197 / 224.599 ms | 530.267 / 227.276 ms | **527.458 / 227.046 ms** |
| Server / wall tokens/s | 18.759 / 12.738 | 18.475 / 14.401 | 18.965 / 12.951 | **19.622 / 14.245** |
| Completion requests | 43 | 28 | 43 | **28** |
| Repairs, original 20 / all 28 | 15 / 15 | 0 / 0 | 15 / 15 | **0 / 0** |
| Original 20 intent | **20/20** | 11/20 | **20/20** | **20/20** |
| All 24 intent | **24/24** | 15/24 | **24/24** | **24/24** |
| Expected tool + valid arguments | **8/8** | 2/8 | **8/8** | **8/8** |
| Escalation | **7/7** | 4/7 | **7/7** | **7/7** |
| Response language / PR #16 French | **9/9 / 4/4** | **9/9 / 4/4** | **9/9 / 4/4** | **9/9 / 4/4** |
| Errors / invalid emitted arguments | **0 / 0** | **0 / 0** | **0 / 0** | **0 / 0** |

Two subsequent default-configuration repeats, with no schema environment override, also passed the new hard quality assertions. The final-code run measured one 1,132.306 ms load, 1,922.509 ms mean turn, 539.421/235.094 ms mean/median TTFT, 19.241 server and 13.877 wall tokens/s, 28 requests, zero repairs and 2,033,897,472 bytes peak RSS; its log is `target/real-inference/speed-final-head-gbnf-cache64.log`. The earlier repeat measured a 1,902.339 ms mean turn (`speed-final-default-gbnf-cache64.log`). The table retains the first matched A/B run; the repeats show normal run variance rather than hiding it.

The top-level `oneOf` eliminated repairs but introduced severe branch bias, so it was rejected despite its lower mean turn. The hybrid form preserved quality but did not reduce repairs; the pinned llama.cpp guide documents that mixing `properties` with `oneOf` is unsupported and unsupported features can be skipped silently. Neither rejected form is the default.

The grammar follows the pinned [GBNF guide](https://github.com/ggml-org/llama.cpp/blob/fae5626b739704da84f9f84f4a1fc9b287a0eccd/grammars/README.md) and [JSON string grammar](https://github.com/ggml-org/llama.cpp/blob/fae5626b739704da84f9f84f4a1fc9b287a0eccd/grammars/json.gbnf). The adopted hand-written GBNF emits the common `{"type":` prefix before branching. It then requires `text` for response/noop, the selected tool and its typed arguments for tool calls, or `task` and `reason` for escalation. Optional fields remain optional, unknown fields remain invalid, and unsupported tool-schema keywords fail closed instead of silently producing a weaker grammar. The current object/string-enum/bounded-string/integer subset covers the registered tools; unsupported future schemas require an explicit converter extension or the Legacy fallback.

Against the matched Legacy bounded-cache row, type-first GBNF reduced mean turn by 36.6%, total test wall time from 83.93 s to 53.58 s (36.2%), and repairs from 15/20 to 0/20 while preserving every quality gate. Mean TTFT decreased only 3.9% and median TTFT 7.5%; constrained decoding primarily removes repair turns rather than guaranteeing a faster first token. Wall tokens/s increased 11.8%, but generated tokens also fell from 1,054 to 747 because repair requests and output mixes changed, so this is not a controlled decode-only speedup. GBNF is now the default; `--legacy-intent-schema` and `--specialist-legacy-intent-schema` retain the reversible fallback.

### Real lifecycle A/B

| Scenario | Test wall | Primary load | Return turn / TTFT | Requests / repairs | Timeout cleanup | Timeout-provider peak RSS |
|---|---:|---:|---:|---:|---:|---:|
| Legacy, server-default cache | 18.31 s | 1,142.812 ms | 1,133.119 / 599.767 ms | 4 / 1 | 317.548 ms | 1,915,617,280 bytes |
| Legacy, cache disabled | 22.69 s | 1,138.135 ms | 3,321.989 / 2,762.019 ms | 4 / 1 | 324.629 ms | 1,915,781,120 bytes |
| Legacy, bounded 64 MiB cache | 18.45 s | 1,131.701 ms | 1,246.750 / 696.093 ms | 4 / 1 | 317.633 ms | 1,915,682,816 bytes |
| **GBNF, bounded 64 MiB cache** | **13.53 s** | **1,138.085 ms** | **1,207.198 / 628.607 ms** | **3 / 0** | **320.784 ms** | **1,915,551,744 bytes** |

Every lifecycle run preserved one primary load and one stand-in specialist load, returned to the primary, unloaded cleanly and left no `llama-server` process. The final-code GBNF repeat took 13.75 s, loaded the primary in 1,187.836 ms, returned in 1,166.233/610.103 ms (turn/TTFT), used 3 requests with 0 repairs, cleaned up the timeout in 315.451 ms and recorded 1,915,670,528 bytes timeout-provider peak RSS (`speed-final-head-gbnf-lifecycle.log`). The timeout case returned a visible 250 ms deadline error, `is_loaded=false`, `needs_cleanup=false` and zero usage after confirmed direct-child cleanup. This is one successful Linux cleanup case, not a guarantee for every OS failure mode or a descendant/process-tree guarantee.

### Reproduction

Run from `apps/jarvis` with existing approved files; none of these commands downloads assets:

```bash
JARVIS_TEST_MEASURE_TTFT=1 \
JARVIS_TEST_SCHEMA_MODE=gbnf \
JARVIS_TEST_PROMPT_CACHE=1 \
JARVIS_TEST_CACHE_RAM_MIB=64 \
JARVIS_TEST_LLAMA_SERVER="$PWD/target/real-inference/llama-b13541/llama-server" \
JARVIS_TEST_LLAMA_MODEL="$PWD/target/real-inference/LFM3-1.7B-Q4_K_M.gguf" \
JARVIS_TEST_API_KEY_FILE="$PWD/target/real-inference/jarvis-smoke-key" \
  cargo test --lib --locked real_cpu_tool_visible_intent_evaluation -- --ignored --nocapture

JARVIS_TEST_MEASURE_TTFT=1 \
JARVIS_TEST_SCHEMA_MODE=gbnf \
JARVIS_TEST_PROMPT_CACHE=1 \
JARVIS_TEST_CACHE_RAM_MIB=64 \
JARVIS_TEST_LLAMA_SERVER="$PWD/target/real-inference/llama-b13541/llama-server" \
JARVIS_TEST_LLAMA_MODEL="$PWD/target/real-inference/LFM3-1.7B-Q4_K_M.gguf" \
JARVIS_TEST_API_KEY_FILE="$PWD/target/real-inference/jarvis-smoke-key" \
  cargo test --test real_inference --locked -- --ignored --nocapture
```

For A/B controls, set `JARVIS_TEST_SCHEMA_MODE=legacy`, `JARVIS_TEST_PROMPT_CACHE=0`, or `JARVIS_TEST_EVAL_RELOAD_EACH=1` independently. Raw logs are in ignored `target/real-inference/speed-*.log`; they are evidence for these runs only and are not committed. One run per scenario does not establish variance, thermal effects or owner-PC gains.

### Owner Ryzen/RX 9060 XT runbook — no GPU result claimed

1. Supply pinned server/model paths and expected SHA-256 hashes locally. Record Windows version, CPU, RAM, AMD driver package, Vulkan loader/ICD manifests, device UUID and the server's selected-device log. Keep authenticated loopback only.
2. Run the same 28-prompt quality gate and lifecycle on CPU first. Repeat at least 5 process-cold and 20 warm-resident blocks; record load, actual content TTFT, server/wall tokens/s, total turn, repairs, RSS/working set, private/shared measurements and all quality gates. Compare normal residency with the explicit reload control, then exercise gaming/pressure eviction and a fixed game replay while recording FPS and frame-time percentiles.
3. Compare Legacy and type-first GBNF independently with the same cache/residency settings. Require the existing intent/tool/argument/escalation/language gates and add a larger held-out bilingual set before generalizing the 0/20 repair result.
4. Only after a pinned Vulkan build passes `test-backend-ops` on the selected RX 9060 XT, compare CPU against Vulkan full offload, then partial offload if needed. Test flash attention `off`/`auto`/`on` separately and record shader/pipeline compilation apart from warm turns. Keep CPU fallback available.
5. Measure dedicated/shared graphics memory with owner-verified DXGI or driver tooling before enabling any VRAM budget or offload default. Core's current CPU zeros are configuration facts, not AMD VRAM telemetry. If measurement is unavailable, mark the gate not run rather than claiming Vulkan, flash-attention or gaming safety.

## Historical scripted/deterministic baseline — not inference and not rerun

Historical command: `target/release/jarvis-bench 2000`.

| Measurement | Mean | p50 | p95 | Max |
|---|---:|---:|---:|---:|
| 2,000 deterministic mock-Search turns (µs) | 20.72 | 20.87 | 32.08 | 118.43 |
| 500 scripted-model no-op turns (µs) | 14.76 | 13.79 | 16.89 | 135.15 |

- Scripted provider: one load and 510 completions including warmups.
- After deterministic turns: resident 2,727,936 bytes; private resident 1,400,832; shared resident 1,327,104; private commit unavailable; virtual 71,139,328 bytes.
- After scripted model: resident 2,854,912 bytes; private resident 1,527,808; shared resident 1,327,104; private commit unavailable; virtual 71,274,496 bytes.
- Memory scope is the current process including its lazy shared watchdog thread. No child process or inference is involved. Virtual size includes thread/runtime reservations and is not resident RAM.

These numbers measure deterministic/scripted code only and must not be compared as model tokens/s or model RAM.

## CLI smoke tests

Current daily-safety release smoke on 2026-12-21 used disposable local directories and passed: typed `no` left the requested folder absent; typed `yes` created the approved folder; `:actions` showed the denial and completed folder creation; denied/approved `:remember` flows confirmed before writing; memory text stayed out of output and the action log; manual `:pressure` denial and confirmed `:standby` followed the same path; and one-shot `what did you just do` returned the empty-log message.

The following earlier baseline smokes are historical and were not rerun for this branch:

- `target/release/jarvis --help`: passed and displayed `--resident-budget-bytes` plus primary/specialist flags.
- `target/release/jarvis-inference-bench --help`: passed and retained explicit local server/model/key requirements and no-download/no-mock behavior.
- `target/release/jarvis --demo --once 'please find the synthetic report'`: passed through scripted intent to mock Search; output labelled synthetic data and made no activation or real-integration claim.
- Default `:status`: reported `resident_budget_bytes: 4294967296`.
- `:status` with `--resident-budget-bytes 1500000000`: reported `resident_budget_bytes: 1500000000`.

## Resource default and voice contract

- Normal, heavy-app and gaming aggregate resident defaults are now 4 GiB. Pressure and standby remain zero. `--resident-budget-bytes N` and `ResourcePolicy::with_resident_budget_bytes(N)` override those three states. Independent VRAM caps and specialist-first eviction are unchanged.
- `docs/jarvis/VOICE-CONTRACT.md` matches draft PR #14 and this safety change: Core `VoiceSession` language JSON accepts only `unknown`/`en`/`fr`, not `auto`. Voice-internal `auto` maps to Core `unknown` or an absent hint. Only final transcripts with resolved `en`/`fr` language may route; unknown/partial transcripts are rejected before actions or context changes. A final `yes`/`no` or `oui`/`non` answers one pending confirmation. Actual ASR/TTS/audio integration remains Voice-owned and is not verified here.

## GitHub CI status

Earlier PR #15 and speed-branch runs are historical and are not evidence for this daily-safety change. This branch adds no workflow and intends local Linux checks only; its commit uses `[skip ci]`. No hosted CI, Windows CI or MSVC result is claimed here.

## What remains unverified or incomplete

- Windows execution, native launcher/memory behavior and MSVC-linked runtime behavior. **Nothing ran on Windows for this branch**, including compile/lint cross-checks.
- AMD Radeon RX 9060 XT, Vulkan offload, dedicated/shared VRAM telemetry, gaming impact and all owner-hardware measurements.
- Generalization beyond the historical fixed 24-prompt tool-visible sample and four-case PR #16 transcript language reproduction, a distinct specialist GGUF, broader bilingual/model quality, automatic confidence/failure detection and autonomous multi-step planning. Type-first GBNF measured 0/20 repairs in that earlier model/run, but other models, quants, tools and prompts remain unverified; production token streaming to Voice/TTS is not implemented by the opt-in telemetry path.
- Network-blocked offline testing, packaging, installation, rollback and distribution/commercial license approval.
- Operational Search, Monitor, Explorer or Storage integration; existing ports/adapters do not prove those applications are merged or operational.
- Real ASR, TTS, wake word, audio devices, barge-in and speech accuracy.
- Autonomous memory writes and multi-process memory-store locking. Persistent memory remains explicit-local-user-only.
- The handoff's original approximately 1 GB resident target. The owner-selected 4 GiB policy default is configurable, but it does not make the measured LFM3 footprint meet the older target.

## Next actions

1. Test on Windows and the owner's Ryzen/Radeon hardware; add per-process AMD/Vulkan VRAM telemetry before enabling GPU offload.
2. Evaluate a distinct specialist and real tool-visible intent accuracy with a larger held-out bilingual suite; re-run the Legacy/GBNF quality and repair comparison for every model, quant and tool-schema change without weakening strict validation or policy.
3. Reduce context/model footprint or revisit the resident target using owner-hardware measurements rather than hiding memory or weakening accounting.
4. When separately approved, run Windows JARVIS checks and report only checks GitHub actually reports; this daily-safety branch intentionally ran none.
5. Connect Search first through its typed API; keep Monitor read-only and unavailable integrations explicit.
6. Complete Voice-owned hardware/ASR/TTS verification against the aligned contract without changing the Core/Voice ownership boundary.
