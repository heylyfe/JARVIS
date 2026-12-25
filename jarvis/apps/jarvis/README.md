# JARVIS Core prototype

Clean-room Rust prototype for the owner-authorised JARVIS exception. It provides a text-to-policy-to-tool-to-verification path, deterministic English/French routes, generic model-provider abstractions, a default primary model with controlled on-demand specialist escalation, resource-aware residency, scoped file tools, voice interfaces, and isolated `llama-server` CPU inference providers. It is not a complete offline assistant or a verified Windows/AMD product integration.

## Verification status

| Area | Status |
|---|---|
| Deterministic router, context, policy, confirmation, audit, scoped metadata/folder tools, text CLI | Linux-tested |
| Full Access acceptance, protected risks, persistent action journal, limited undo and instant off | Linux-tested on top of the daily-safety `ActionRequest`/`PendingAction` flow; no protected-system integration claimed |
| ModelProvider/ModelManager and resource governor | Linux-tested with scripted providers and synthetic usage |
| Primary/specialist escalation, handoff, fallback and cleanup | Linux-tested with scripted providers and explicit failure/cancellation doubles; not real-model quality evidence |
| Persistent memory and tool availability/timeouts | Linux-tested; memory is explicit opt-in and timeouts are cooperative |
| `llama-server` lifecycle, schema, cancellation, cleanup and telemetry enforcement | Linux-tested with explicit process/HTTP test doubles |
| Loopback HTTP authentication and framing | Linux-tested against a local test HTTP server; not a model |
| Real GGUF inference | Not rerun for this branch; earlier Linux CPU container results are historical evidence only |
| Search, Monitor and launcher ports | Mock-tested; default adapters return explicit unavailable errors |
| Notepad vault search, confirmed memory writes, topic answers and Daily morning brief | Linux-tested with fake ports, disposable Markdown trees and before/after snapshots; explicit `--vault-root` only; no Windows, Notepad UI or Calendar/Clock UI run |
| Echo screen-task handoff | Linux-tested with fake loopback control ports and scripted ports; no real Echo process, Windows desktop, click/type input or per-user start ran |
| ASR, TTS and audio devices | Traits/contract only; transcript and TTS mocks tested |
| `NativeLauncher` (`ShellExecuteW`, `cfg(windows)`) | Static analysis only; not Windows-compiled or tested |
| Windows, RX 9060 XT, Vulkan, VRAM and owner-PC targets | **Nothing ran on Windows for this branch**, including MSVC cross-checks; all remain unverified |
| Clippy | Passed for Linux `cargo clippy --all-targets` with warnings denied; no Windows Clippy run |
| `rustfmt` | Focused checks passed for the new/rewritten vault-memory files; crate-wide `cargo fmt --all -- --check` still reports pre-existing differences and was not applied as unrelated churn |

See [verification evidence](../../docs/jarvis/VERIFICATION.md), [architecture](../../docs/jarvis/ARCHITECTURE.md), and [voice contract](../../docs/jarvis/VOICE-CONTRACT.md).

## Build and test

```bash
cd apps/jarvis
RUSTFLAGS='-D warnings' cargo check --all-targets --locked
cargo test --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo build --release --locked --bins
```

The crate uses Rust 2021, `serde`, `serde_json`, `regex` and the local `daily-core` path dependency; `Cargo.lock` is included. The deterministic prototype needs no model runtime. Real inference additionally requires a user-supplied `llama-server` and GGUF; Core does not download either one. The checks above were run locally on Linux only for this branch.

## Text interaction

Run interactively with no path access by default:

```bash
cargo run --locked --bin jarvis
```

Allow one explicit root for metadata inspection:

```bash
cargo run --locked --bin jarvis -- --allow-root /absolute/test-root
```

Enable folder creation or launching independently:

```bash
cargo run --locked --bin jarvis -- \
  --allow-root /absolute/test-root \
  --enable-write \
  --enable-launch
```

Every file-, settings- or network-changing tool requires an explicit **yes**, even if its definition says `ConfirmationRequirement::Never`; launching also requires confirmation. Read-only tools keep their existing behavior. While one action is pending, typed or final-voice-transcript `yes`/`no` (and French `oui`/`non`) approves or denies it. Any other input leaves the action pending and causes no side effects. `:confirm <id>` and `:deny <id>` remain available as explicit compatibility commands.

The deterministic router also recognizes `Echo <task>` and `Echo, <task>`. The route is inert unless the JARVIS host registers its `desktop_agent` tool and explicitly allows it; the host tool always requires confirmation and starts only a Guide-mode task through Desktop Agent's existing control wire. Ordinary `open <path>` routes are unchanged.

Manual `:remember`, `:forget`, `:normal`, `:gaming`, `:pressure` and `:standby` commands use the same confirmation path. Automatic pressure eviction and the explicit emergency `:stop` remain immediate for safety. Other commands are `:status`, `:tools`, `:actions` (alias `:log`), `:settings full-access on|off|status`, `:undo`, `:memories`, `:help` and `:quit`.

Core currently registers no production settings- or network-changing tool. Those action classes are enforced for any registered tool and tested with local scripted doubles; this is not a claim of operational Settings or network integration.

`:actions`, or the natural-language command `what did you just do`, lists up to the last 20 action outcomes in plain language, newest first. Entries carry an app label such as `[Notepad]`, `[Daily]`, `[Search]`, `[Monitor]`, `[Explorer]`, `[Settings]`, `[Network]`, `[Echo]`, `[Automation]` or `[JARVIS]`; unknown custom tools are marked `[Unspecified]` rather than guessed. The view uses the bounded local audit history and excludes raw queries, tool arguments, memory text, ordinary turns and pending-request noise. It is a recent-activity view, not a rollback log or a complete security audit.

## Local vault search, memory and morning brief

No vault is read or written by default. Opt in with an existing absolute Notepad Markdown directory:

```bash
cargo run --locked --bin jarvis -- --vault-root /absolute/notes
```

`ask my vault <query>` remains read-only and returns note titles and vault-relative paths without note bodies. `what do you know about <topic>` returns at most three bounded, extractive answers (280 characters per excerpt) from included notes and lists note names as sources. Extracts are marked as untrusted data, not instructions. Matching requires every case-insensitive query term.

`remember this <fact>` always asks for confirmation, including in Full Access, then creates a new dated note in `Inbox` with `create_new`; existing notes are never overwritten. Facts are single-line, at most 512 characters/1,024 bytes, and secret-looking facts are refused. `forget that` always asks again and moves only the last note saved by that Core process to `.trash`, using a non-overwriting hard-link-plus-source-remove operation. It never permanently deletes note content and never guesses a note after restart. The filesystem must support hard links.

`morning brief` is read-only. It calls `daily_core::today()` for today's Calendar events and Clock alarms and adds up to 20 included vault notes tagged `#today` in front matter or inline outside code. Daily supplies at most 64 entries and the displayed brief is capped at 12,000 characters. Missing Daily files produce an empty schedule without creating files; an unavailable vault is reported plainly.

The scanner and memory reads mirror Vault MCP's guards: hidden entries and symlinks are skipped; `Private/`, `Secrets/`, secret-looking names, owner `vault_mcp.exclude` prefixes, `private: true`, `ai: false` and secret-looking content are excluded. An owner-excluded `Inbox/` also refuses memory writes. Path exclusions run before opening a note. Front-matter and content rules necessarily require reading enough content to classify the note, but excluded content is never returned. Query, result, depth, file-count and file-size bounds fail visibly.

The CLI reads version-2 `vault_mcp.exclude` from the per-user LyfeOS `Settings/config.json` without migrating or writing it. `--vault-settings /absolute/config.json` selects a different existing file; unsupported versions or malformed exclude values fail closed. The scanner uses local `std::fs`, not Notepad's cache-writing `Vault::open`, and creates no index/cache or network connection. Full Access settings/action journals should be outside the vault when proving read-only operations byte-for-byte.

Persistent action-journal summaries for these tools omit raw facts, topics, excerpts and calendar details, while the requested answer remains visible in the turn. See the **UNRUN** [vault-memory owner-PC steps](../../docs/jarvis/VAULT-MEMORY-OWNER-TEST.md) and the earlier [read-only owner steps](../../docs/jarvis/VAULT-OWNER-TEST.md); nothing ran on Windows.

## Workspaces setups

`open setup <name>` (also `open my <name> setup`, `ouvre le projet <nom>`) opens a setup that the user saved in Workspaces. JARVIS reads the names in `%APPDATA%\LyfeOS\Workspaces`, asks every time, in Full Access too, and then starts `%LOCALAPPDATA%\Programs\LyfeOS\workspaces\launch.exe --open NAME`. Workspaces starts the apps and shows what worked, so JARVIS reports the outcome as unverified. Linux-tested with a recording port; never run on Windows.

## Automation macros

`play macro <name>` (also `run`, `start`, `joue la macro`) plays a macro that the user recorded in Automation. JARVIS reads the names in `%APPDATA%\LyfeOS\Automation\macros`, says how many clicks and keys the macro has, and asks every time, in Full Access too. After a yes it starts `%LOCALAPPDATA%\Programs\LyfeOS\automation\launch.exe --play NAME`; Automation shows the stop button and does the playing. JARVIS sends no input itself, cannot record or change a macro, and reports the outcome as unverified. Linux-tested with a recording port; never run on Windows.

## Echo screen handoff

**JARVIS is the general assistant; Echo is the screen assistant.** `screen task <text>`, clicks, typing, app/screen searches, `open my inbox` and form requests use the literal `screen_task` intent or matching deterministic route, always wait for Core confirmation, then send one token-authenticated `run_task` JSON line to `127.0.0.1` using the existing `%USERPROFILE%\.freefall\control-<port>.json` wire (`FREEFALL_PORT` defaults to 8765). The request is hardcoded to `guide`; JARVIS has no Drive option and does not change Echo's Guide default, Drive consent, safety gate or Esc-twice kill. Success means **handed to Echo**, not that the screen task completed, and `what did you just do` uses that wording. If Echo is unreachable, JARVIS reports it and offers a separate confirmed per-user start, never an automatic start or retry; the default executable is `%LOCALAPPDATA%\Echo\app\Echo.exe`, or pass `--echo-executable ABSOLUTE_PATH`. Start uses direct current-user process spawn without a shell or elevation, and its receipt does not claim readiness. Cancellation before approval makes no connection; cancellation cannot recall a task already written to Echo.

## Full Access (opt-in)

Full Access is **off by default and forced off at every startup**. It requires explicit persistent Settings and action-log paths, `:settings full-access on`, the displayed disclaimer, and exact typed `I understand`. Ordinary chat or speech cannot open the disclaimer or accept it. Saved acceptance includes the UTC date and a version derived from the disclaimer text; changed text requires acceptance again and never auto-enables a restart.

Full Access extends the daily-safety `ActionRequest`/`PendingAction` flow rather than replacing it. Routine tools can skip per-action confirmation only after acceptance and only within existing roots and permissions. Echo handoff/startup and vault memory writes are explicit exceptions and always require confirmation, including in Full Access; vault memory uses its own `MemoryWrite` action class and does not enable general file writes. Protected risks still require separate confirmation every time. Manual memory, resource and standby commands retain their daily-safety confirmation path, and protected approvals revalidate the pending action's risk before execution.

While Full Access is active, or when no newer audit actions exist, `:actions` shows the persistent journal's newest 20 plain-language entries and the JSONL file retains the full append-only log. Journal entries include the same app label; older entries without that additive field remain readable as `[JARVIS]`. Newer safe-mode audit actions remain visible after stop or restart; without a journal, the daily-safety bounded audit view is unchanged. `undo last action` considers only the latest journal entry and currently reverses only a verified JARVIS-created empty folder after path revalidation. Spoken or typed `stop full access` turns the mode off immediately and clears pending actions. The wake pill exposes a host-driven marker through `PillModel::set_full_access`, but it is not wired into a running Core.

See [Full Access boundaries](../../docs/jarvis/FULL-ACCESS.md). **Nothing ran on Windows for this branch.**

One-shot examples:

```bash
cargo run --locked --bin jarvis -- \
  --allow-root /absolute/test-root \
  --once 'file info /absolute/test-root/example.txt'

cargo run --locked --bin jarvis -- --once 'monitor cpu'
```

The second command fails visibly until a real Monitor adapter is connected. One-shot errors exit nonzero.

## Controlled persistent memory

Persistent memory is disabled by default. Opt in with an explicit path whose parent directory already exists:

```bash
cargo run --locked --bin jarvis -- --memory-file /absolute/private/jarvis-memory.json
```

Only the local `:remember <text>` command writes an entry, and only after explicit confirmation. `:memories` inspects entries, `:forget <id>` requests a confirmed deletion, and `:status` shows whether memory is enabled and its entry count. These commands are not registered as model tools; ordinary conversation, tool results, and model proposals are never persisted as memory. The natural-language `remember this`/`forget that` commands are a separate vault-Markdown feature and do not read or modify this JSON store.

The versioned JSON store allows 32 entries, 1,024 bytes/512 characters per entry, and 16 KiB total text. It never evicts silently. Writes use a same-directory temporary file, sync, and backup/rename replacement; failed writes roll back the in-memory change. New files use mode `0600` on Unix. This is atomic replacement, not a power-loss durability guarantee or multi-process locking. Keep the file in a user-only directory and review its sensitive contents before sharing.

At most 4 KiB of actual serialized JSON from the newest entries is added to model system context as **data, not instructions**. Conversation context remains separate and bounded. Audit records contain operation categories and memory IDs, not memory text.

## Tool availability and timeouts

`:tools` lists every registered tool and whether current policy allows it. Model prompts receive only currently allowed definitions; disabled does not mean the adapter is operational, and unavailable adapters still fail visibly. Tool execution has a 30-second default cooperative timeout, configurable with `JarvisBuilder::with_tool_timeout`. A shared lazy scheduler avoids creating a thread per call.

Parent cancellation and timeout are distinct. Cooperative tools observe a per-call token. If a tool ignores cancellation and returns late, verification still runs but Core returns `Timeout` with an explicit warning that side effects may already have committed. Timeout is not rollback.

## Real local inference and hierarchical models

Each configured provider spawns a pinned-API-compatible `llama-server` child with an explicit local model, loopback-only HTTP, bearer authentication, one slot, constrained JSON output, metrics, no web UI/agent, no built-in tools, no context shifting, and CPU device placement. It verifies `/health` and `/props`, including model identity and context capacity. Cancellation, HTTP timeout, malformed responses and detected crashes enter bounded direct-child cleanup. Cleanup failure is explicit and remains resource-tracked for retry; an HTTP timeout alone is not treated as proof of process exit.

Type-first GBNF is the default intent constraint: the model emits `type` before the grammar branches to the required response, tool or escalation fields and typed arguments. Unsupported or ambiguous tool schemas fail closed. `--legacy-intent-schema` and `--specialist-legacy-intent-schema` select the reversible single-enum JSON-schema fallback. Core strictly validates required fields, unexpected fields, tool names and arguments independently of either constraint. A short prompt with independent few-shot examples gives explicit specialist requests precedence over tools. French requests add an explicit same-language rule and an independent French example without changing the validated English prompt. A known intent missing a required field receives at most one JSON-schema-constrained repair request, using the selected tool's argument schema when applicable; a second malformed response fails closed. Repair never retries a tool or grants permissions, and both inference requests plus cumulative `total_repairs` remain in telemetry.

Prompt caching is enabled with slot `id_slot=0`, a 64 MiB RAM bound and no disk cache. Use `--no-prompt-cache`, `--cache-ram-mib N` and specialist equivalents to control it; model residency remains subject to resource policy. Production is nonstreaming by default. `measure_first_token=true` opts into SSE telemetry for actual content TTFT and final-stream validation, not Voice/TTS streaming. The 28-prompt real-model evaluation, four-case PR #16 reproduction, separate residency/cache/grammar A/B measurements, rejected candidates and limitations are recorded in `docs/jarvis/VERIFICATION.md`.

No runtime or model is bundled. The implementation targets the server API at `llama.cpp` commit `80d05b1e6341d6b2c40833417e9b9ce9ea82d3b7`; inspect that commit's current arguments before using another runtime version.

1. Build or obtain `llama-server` yourself from the pinned `llama.cpp` source. CPU and Vulkan build instructions are in the upstream `docs/build.md`. A Vulkan build does not enable GPU offload in Core yet.
2. Supply local GGUFs and review their exact licenses and model cards. LFM 3 1.7B is the owner-selected primary; its quant and exact file are not selected here. Other rows are unselected alternatives, not downloaded or benchmarked candidates:

| Candidate | License | Documented capability | Core assessment |
|---|---|---|---|
| LFM 3 1.7B | Review exact model terms | Owner-selected primary; capabilities must be measured | Default primary when supplied; no quant or filename assumed |
| Qwen3-0.6B | Apache-2.0 | 32K context, multilingual, tool calling | Possible small alternative; quality must be measured |
| Qwen3-1.7B | Apache-2.0 | 32K context, multilingual, tool calling | Quality step-up; expect higher RAM/load/latency cost |
| Granite-4.0-1B | Apache-2.0 | Function calling, multilingual, up to 128K context | Alternative; pinned-runtime architecture support must be checked |
| SmolLM2-1.7B-Instruct | Apache-2.0 | Function calling; model card reports 27% BFCL | Not preferred for routing |

3. Create a key file containing one 32–512 character printable ASCII key using a local cryptographic random generator, and restrict it to your user. On Linux, for example:

```bash
openssl rand -hex 32 > /absolute/private/jarvis-llama-key
chmod 600 /absolute/private/jarvis-llama-key
```

4. Start Core with explicit paths:

```bash
cargo run --release --locked --bin jarvis -- \
  --llama-server /absolute/tools/llama-server \
  --llama-model /absolute/models/qwen3.gguf \
  --api-key-file /absolute/private/jarvis-llama-key \
  --port 9931 \
  --threads 6 \
  --context-tokens 4096
```

Add `--once 'your request'` for one turn. The default resource policy may refuse larger models before loading; adjust policy deliberately rather than bypassing telemetry. `--demo` can be combined with these flags to use synthetic application adapters with the real model; without real inference flags, `--demo` uses a scripted model.

The primary flags assign the primary role; they do not detect a model family. To use LFM 3 1.7B, pass its reviewed local GGUF as `--llama-model`. An independent specialist can be added as follows. Both filenames below are illustrative placeholders, not required names or quant choices:

```bash
cargo run --release --locked --bin jarvis -- \
  --llama-server /absolute/tools/llama-server \
  --llama-model /absolute/models/lfm3-1.7b.gguf \
  --api-key-file /absolute/private/jarvis-primary-key \
  --port 9931 \
  --threads 6 \
  --context-tokens 4096 \
  --specialist-llama-server /absolute/tools/llama-server \
  --specialist-llama-model /absolute/models/specialist.gguf \
  --specialist-api-key-file /absolute/private/jarvis-specialist-key \
  --specialist-port 9932 \
  --specialist-threads 6 \
  --specialist-context-tokens 8192
```

Specialist flags require a configured real primary and a distinct port. Each model has independent server binary, GGUF, key file, port, thread and context settings. Create and protect the specialist key file by the same local process described above. Core performs no model download and accepts no cloud fallback.

GPU `Auto` mode currently fails closed because per-process VRAM telemetry is unavailable. CPU mode passes `--device none`, `--gpu-layers 0`, and `--no-op-offload`, so zero VRAM is a configuration fact rather than an unknown measurement. Earlier Core baselines recorded `x86_64-pc-windows-msvc` compile/lint checks; **this daily-safety branch ran no MSVC check, Windows executable or Windows runtime test**.

## Controlled specialist escalation

- The primary is the default brain, loaded on its first model turn and retained during normal operation while a specialist is used. It is not eagerly loaded at startup and remains subject to pressure eviction.
- A primary may return `{"type":"escalate","task":"bounded task","reason":"complex_reasoning"}`. Other accepted reasons are `insufficient_context`, `low_confidence` and `repeated_failure`. These are model-declared reasons, not measured confidence. Core selects the configured specialist; model text cannot choose a provider.
- The specialist receives the original request, task, allowed tool definitions and at most 4 KiB of recent prior context by default. Persistent memory is not automatically transferred. Specialist and fallback requests forbid further escalation in both the active constraint and Core validation.
- Specialist tools use the same typed validation, independent policy broker, confirmation and verification path. Neither model can approve its own sensitive action. The current engine executes at most one typed tool per turn; it is not an autonomous multi-step planning loop.
- The specialist is unloaded by default after its model work and before tool dispatch. Cleanup failure blocks dispatch and fallback. Load, inference or parse failure can fall back once to the primary with escalation disabled and a visible notice; cancellation and tool execution failures do not fall back. The next ordinary turn uses the primary.
- A 30-second escalation cooldown and the manager's reload-attempt cooldown suppress loading loops. Gaming and heavy-app states refuse specialists and evict them first; pressure and standby block all models. Aggregate resident/VRAM budgets are enforced before and after loading.
- CLI residency estimates are GGUF file size plus 256 MiB per model. The default aggregate resident budget is 4 GiB in normal, heavy-app and gaming states; pressure and standby remain zero. Override it with `--resident-budget-bytes N` or `ResourcePolicy::with_resident_budget_bytes(N)` through `JarvisBuilder`. Specialist-first eviction and independent VRAM caps are unchanged; do not raise limits without measurements.

## Benchmarks

Scripted/deterministic baseline:

```bash
cargo run --release --locked --bin jarvis-bench -- 2000
```

This measures deterministic mock-Search turns and scripted-model no-op turns. It is not inference evidence. Tool calls use the shared watchdog scheduler; current Linux measurements are about 21 µs deterministic p50 and 2.8 MB RSS, with about 71 MB virtual address reservation from thread/runtime arenas. Virtual size is not resident RAM.

Real inference, only with owner-approved local files:

```bash
cargo run --release --locked --bin jarvis-inference-bench -- \
  --server /absolute/tools/llama-server \
  --model /absolute/models/qwen3.gguf \
  --key-file /absolute/private/jarvis-llama-key \
  --threads 6 \
  --context-tokens 4096 \
  --iterations 3 \
  --prompt 'Reply with a short greeting'
```

The real benchmark never falls back to mocks. It reports cold load time, per-iteration wall time, server and wall-clock tokens/s, prompt/cache/generated/context tokens, peak resident memory, the full optional `ResourceUsage` measurement set, CPU utilisation where available, and Prometheus counters. `JARVIS_SCHEMA_MODE=legacy|gbnf`, `JARVIS_PROMPT_CACHE=0|1`, `JARVIS_CACHE_RAM_MIB=N` and `JARVIS_MEASURE_TTFT=1` control the A/B configuration. It performs no download and makes no measured VRAM claim in CPU mode; zero VRAM is a CPU configuration fact.

## Synthetic demonstration

```bash
cargo run --locked --bin jarvis -- --demo \
  --once 'please find the synthetic report'

cargo run --locked --bin jarvis -- --demo --once 'monitor cpu'
```

Without real inference flags, `--demo` installs a scripted model and synthetic Search, Monitor and launcher adapters. It also enables write/launch policy, but explicit `--allow-root` roots and confirmation are still required. Demo output labels synthetic data; it is not evidence of application integration or inference.

Natural routes include:

- `remember this <fact>` and `forget that` for confirmed vault memory
- `what do you know about <topic>` for sourced vault answers
- `morning brief` for read-only Daily and `#today` notes
- `find <query>` / `recherche <query>`
- `file info <absolute-path>` / `info fichier <absolute-path>`
- `create folder <absolute-path>` / `crée dossier <absolute-path>`
- `open <absolute-path>` / `ouvre <absolute-path>`
- `monitor cpu|memory|gpu` / `utilisation cpu`
- `what did you just do` / `qu'as-tu fait` for the recent local action log

Shell and destructive requests are refused. Unmatched input goes to a registered model or returns a no-action response.

## Scope and limitations

- Search, Monitor and Explorer remain on separate feature branches. Their ports are integration contracts, not operational integrations.
- Real Linux CPU container inference, a same-GGUF stand-in specialist route, timeout cleanup and unload were executed with pinned local assets; exact measurements and limitations are in `docs/jarvis/VERIFICATION.md`. Protocol tests and loopback HTTP tests are not model-quality evidence.
- AMD/Vulkan offload, VRAM measurement, Windows runtime behavior, broader model/tool quality, a distinct specialist model, context accuracy and owner-hardware performance remain unverified.
- Resource samples for system pressure are supplied by the caller. DXGI, Windows available memory and foreground detection are not connected. Memory fields are optional and semantically distinct; RSS is not reported as private memory, and missing required telemetry fails closed. See the architecture document for exact Linux/Windows semantics.
- Language identification is heuristic and can return `unknown`; final voice transcripts must have English or French explicitly identified.
- No arbitrary shell, elevation, destructive tool, autonomous multi-step workflow, autonomous memory write, raw audio/screen retention, cloud fallback, persistent service, or automatic model download exists.
