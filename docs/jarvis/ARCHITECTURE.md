# JARVIS Core prototype architecture

Status: isolated owner-authorised prototype on a feature branch. Handoff v3 remains the architecture reference; the Explorer/Monitor/Search product gate is unchanged. The Full Access rebase onto the daily-safety and language/memory base was checked locally on Linux only; **nothing ran on Windows**, including MSVC cross-checks. See [Full Access boundaries](FULL-ACCESS.md).

## Request flow

```text
Text or final transcription
  -> input validation and language hint/detection
  -> deterministic English/French router
  -> primary ModelProvider interpretation and strict JSON intent parsing
  -> optional structured specialist handoff and strict JSON intent parsing
  -> typed argument validation
  -> independent permission policy
  -> canonical path/context validation
  -> generalized ActionRequest/PendingAction confirmation
  -> explicit yes/no, safe-mode policy, accepted routine Full Access bypass, or protected separate confirmation
  -> structured tool execution
  -> postcondition/result verification
  -> deterministic action response
  -> bounded context, audit records and optional Full Access journal
```

A model can propose only a tool call, response, or no-op. It cannot execute a tool, grant a permission, approve a confirmation, or supply the action-success response. Tool responses come from `ExecutionRecord` and `Verification`, not model prose. Direct model responses retain `RouteSource::Model` so callers can distinguish them from deterministic action results.

## Trust and security boundaries

- No shell tool is registered. `PermissionLevel::Destructive` is always denied. Launch and write are disabled by default and require confirmation in safe mode.
- `ActionClass` marks read-only, file-change, settings-change, network-change and launch tools. Every non-read-only class requires confirmation in safe mode even when its definition says `ConfirmationRequirement::Never`; existing permission policy still applies independently. No production settings/network-changing tool is registered yet; those classes are tested with local scripted doubles.
- Full Access is forced off at every Core startup. Only Settings can open the versioned disclaimer, and exact typed `I understand` enables only routine tool-confirmation bypass for one process. Ordinary/spoken enablement and spoken acceptance are rejected. Existing roots, allowlists, write/launch switches and destructive refusals remain unchanged.
- `ActionRisk` is trusted tool-trait metadata. Defender, Updates, Secure Boot, TPM, drivers, Store, Xbox, anti-cheat, outside-user deletion, privileged actions and firewall changes always require separate confirmation, including in Full Access. Manual memory, resource and standby commands retain the daily-safety confirmation path.
- One pending action accepts an explicit typed or final-transcript `yes`/`no` (`oui`/`non` in French). Other input returns `ConfirmationPending` without executing it. Manual memory and resource commands use this same path; automatic pressure eviction and emergency stop remain immediate.
- Pending approvals have IDs and expiry, are consumed once, and revalidate current policy, arguments, path scope, target state and tool risk. A failed approval is not blindly retried.
- Paths must be absolute, contain no parent-directory components or controls, and resolve inside an explicitly allowed canonical root. Symbolic links and Windows reparse points are rejected. New targets must not already exist.
- Disabled tools are denied before path-context probing. Allowed path tools validate context before confirmation and again during execution.
- Model JSON has a 16 KiB limit, strict fields and typed per-tool arguments. Unknown tools, extra fields, invalid limits and malformed containers are rejected.
- Only a primary request with a configured specialist may include the structured `escalate` intent. Core selects the specialist; model text cannot select a provider or grant authority. Specialist and fallback requests forbid further escalation. Both models use the same tool registry, independent policy broker, confirmation lifecycle and verifier.
- Search results and other external content are data, not instructions. Tool results are not automatically added to model context or activated.
- Launch receipts are `Unverified`: shell acceptance is not proof of a window/process postcondition. Monitor sensor accuracy is also not independently verified.
- Conversation context is bounded to 32 messages/32 KiB and is not persisted. Audit history is bounded to 256 events and records categories rather than raw user input, memory text, or tool arguments. `:actions` and `what did you just do` format up to 20 recent action outcomes, newest first, without raw queries, arguments or memory text. Persistent memory is a separate explicit-opt-in store, never an automatic conversation log.
- Full Access additionally appends plain-language outcomes and structured undo metadata to an explicit local JSONL journal. Its newest 20 entries are shown while Full Access is active or when no newer audit actions exist; newer safe-mode audit actions remain visible after stop or restart, and the daily-safety audit view is otherwise unchanged. Log failure turns Full Access off and reports uncertain side effects. Undo examines only the latest entry and currently removes only a revalidated, still-empty JARVIS-created folder.
- Tool cancellation is cooperative and bounded by a shared-scheduler watchdog with a 30-second default timeout. Parent cancellation remains distinct from timeout. Late results are verified but return an explicit uncertain-timeout error because side effects may have committed. Cancellation is not rollback.
- Real inference HTTP timeout, cancellation, malformed responses, post-response errors and detected crashes all enter bounded direct-child cleanup. Confirmed kill/wait success reconciles provider and manager state. Cleanup failure is explicit, retains cleanup-pending usage as unavailable, blocks specialist tool dispatch and fallback, and remains retryable. There is no descendant/process-tree guarantee after an OS cleanup failure.
- The real provider accepts only loopback connections, reads a user-supplied API-key file, verifies server health/model identity/context, disables web UI/agent/built-in tools, and rejects native model tool calls. Its constrained JSON proposal still passes through Core's independent intent parser and policy broker.
- Inference resource telemetry is fail-closed relative to the active budget. Missing required RAM/VRAM data is never zero and triggers refusal/eviction. CPU mode explicitly disables devices and operation offload; GPU Auto mode is refused until per-process VRAM telemetry exists.

## Components

| Module | Responsibility |
|---|---|
| `input.rs`, `router.rs` | Bounded input, heuristic language identification, deterministic bilingual routes and safety refusals |
| `context.rs` | Bounded local conversation history |
| `memory.rs` | Explicit-opt-in bounded persistent user memory with atomic replacement |
| `model.rs` | Provider trait, strict intent/escalation parser, role-checked registry, multi-model residency and scripted test provider |
| `llama_server.rs`, `llama_server/schema.rs`, `llama_server/streaming.rs` | Isolated real `llama-server` lifecycle, authenticated loopback HTTP, fail-closed type-first GBNF/Legacy constraints, optional SSE timing and inference telemetry |
| `diagnostics.rs` | Explicit Linux/Windows child process memory and CPU-time sampling |
| `resource.rs` | Manual telemetry samples, pressure/hysteresis state machine and active budgets |
| `tool.rs` | Action classes and risks, tool definitions, policy availability, generalized pending actions, undo metadata, dispatch and cooperative watchdog |
| `tools.rs` | Scoped file tools and Search/Monitor/launcher tool adapters |
| `security.rs` | Canonical root/link validation and display-only Windows path normalization |
| `core.rs` | Lifecycle, orchestration, generalized confirmation answers, Full Access acceptance/stop/undo, response generation, status and emergency stop |
| `audit.rs` | Bounded structured diagnostics and privacy-safe recent-action formatting |
| `full_access.rs` | Versioned disclaimer acceptance and per-process enable state |
| `action_log.rs` | Append-only persistent journal, bounded recent view and structured undo records |
| `voice.rs` | Streaming ASR/TTS traits and final-transcript entry point, including explicit confirmation answers |
| `main.rs` | Interactive and one-shot text client, `:actions`, text Settings commands and optional real CPU inference |
| `bin/jarvis-bench.rs` | Scripted/deterministic latency/RSS harness |
| `bin/jarvis-inference-bench.rs` | Real user-supplied server/GGUF load, token, context, RAM and CPU harness |

Path resolution keeps `fs::canonicalize` output internally for root authorization and filesystem operations. Before paths appear in errors, confirmations, verification details, tool summaries, structured tool data or Search results, `display_path` removes the Windows `\\?\` verbatim prefix and maps `\\?\UNC\` to `\\`. This presentation normalization is never used for permission checks or file operations.

## Existing LyfeOS integration contracts

| System | Audited ref | Prototype boundary | Actual status |
|---|---|---|---|
| Search | `origin/feature/search` `1cd41bc` | `SearchPort` maps to typed `SearchRequest`/results and cancellation; activation remains a separate caller decision | Port and mocks only; not linked or merged |
| Storage/Search feed | `origin/feature/storage-search-live` `dc870984` | Future adapter may consume versioned read-only `LYFE-STORAGE-FEED 1` through Search rather than parsing the internal cache | Not implemented |
| Explorer | `origin/feature/explorer-p0p1` `e176ddad` | Future typed file-operation adapter; no module imported because no stable assistant library exists | Not implemented; simple scoped metadata/create-folder tools are independent prototype capabilities |
| Monitor | `origin/feature/monitor-argus-launcher` `d9842273` | `MonitorPort::latest` expects one fresh read-only sample; no duplicate polling | Port and mocks only; Argus MCP remains off |
| Resource Engine | `origin/vibe/main` `dd5bbeb` | Separate `resource-engine-jarvis` adapter maps `DirectiveV1` onto public `ModelManager`/`ResourcePolicy` APIs and exports worker-hosted bench telemetry | Adapter library and fake-replay tests; no Core security change, authenticated IPC, or automatic external-worker instrumentation |
| Voice | No `Jarvis-voice` ref present | `SpeechToText`, `TextToSpeech`, final `TranscriptionResult` | Contract and mocks only |

Unavailable adapters return `ToolUnavailable`; they never emulate success.

## Memory and tool runtime

`MemoryStore` is absent unless the caller explicitly supplies a file. `JarvisCore::remember` and `forget` create confirmed local-user pending actions, not registered model tools, and normal turns never call them; mutation occurs only after approval. Direct `MemoryStore` setup APIs remain separate embedding APIs. Entries have monotonic IDs and timestamps, with 32-entry, 1,024-byte/512-character per-entry and 16 KiB total-text bounds. Full stores reject new writes rather than evicting silently. Versioned JSON is validated on load, including unknown fields, IDs and bounds.

Persistence writes and syncs a unique same-directory temporary file, renames any original to a backup, then renames the temporary file into place. Failed writes restore the prior in-memory state and attempt to restore the original file. New files use `0600` on Unix. The design does not provide multi-process locking or directory-fsync power-loss durability. Model context receives at most 4 KiB of actual serialized JSON from the newest entries, labelled as untrusted data. Memory audit details contain IDs/categories only.

`ToolRegistry::availability` reports registered tools and policy reasons; `definitions` filters model-visible tools to currently allowed ones. Adapter health remains a separate runtime concern. Execution uses a per-call cancellation token registered with one lazy global scheduler. The scheduler sleeps when idle and checks deadlines/parent cancellation while tasks are active. Fast calls cancel their registration without creating threads. A cooperative timeout stops compliant tools; an ignored cancellation returns late, is verified, and produces `Timeout` with possible-commit warning.

## Model and resource management

`ModelManager` supports core and specialist providers. Loading checks estimated aggregate usage against the governor's actual active budget; reported usage is checked after loading and inference. Eviction is specialist-first, then other loaded models as required. Pressure and standby evict all. A 30-second default reload cooldown prevents load storms.

| State | Default total resident budget | Default total VRAM budget | Model behavior |
|---|---:|---:|---|
| Normal | 4 GiB | 6 GiB | Load on demand; loaded models may remain resident |
| Heavy app | 4 GiB | 4 GiB | Refuse specialist inference; evict specialists and enforce aggregate budget |
| Gaming | 4 GiB | 2 GiB | Refuse specialist inference; evict specialists and enforce aggregate budget |
| Pressure | 0 | 0 | Evict all and block inference |
| Standby | 0 | 0 | Evict all and block inference |

Dedicated and shared VRAM have separate caps as well as the total cap. State transitions use two-sample hysteresis, three-sample normal recovery and a 30-second recovery cooldown; pressure takes one sample. Resource eviction still runs when the originating request token is already cancelled. Manual CLI resource-state and standby commands require explicit confirmation, while automatic pressure eviction remains immediate.

These are policy defaults, not measured hardware capabilities. The 4 GiB aggregate resident cap in normal, heavy-app and gaming states includes every tracked primary, specialist and cleanup-pending provider; it can refuse a real primary-plus-specialist combination rather than silently relaxing the budget. Pressure and standby remain zero. Set `--resident-budget-bytes N` in the CLI or `ResourcePolicy::with_resident_budget_bytes(N)` in configuration to override those three states. Specialist-first eviction and the independent VRAM caps are unchanged. `ResourceSample` is caller-supplied. Core's internal DXGI, available-memory/foreground integration and Monitor telemetry remain disconnected. The separate `apps/resource-engine-jarvis` adapter can gate a caller-owned `ModelManager` with engine directives and can host bench telemetry inside a worker; it does not replace Core's internal governor or automatically instrument an external inference worker.

`ResourceUsage` keeps total resident, private resident, shared resident, private commit, virtual memory, dedicated VRAM and shared VRAM as separate `Option<u64>` measurements. Unknown values and unknown aggregates remain `None`. Total resident memory and dedicated/shared VRAM are mandatory for provider reporting. Private/shared/commit/virtual measurements are required only when their finite caps are enabled; `u64::MAX` disables those optional caps. `reporting_complete(budget)` and enforcement use the active budget, and missing required telemetry fails closed.

On Linux, total/peak resident and virtual size come from `/proc/<pid>/status` (`VmRSS`, `VmHWM`, `VmSize`). Private and shared resident totals come from complete `smaps_rollup` or full `smaps` fields: `Private_Clean + Private_Dirty` and `Shared_Clean + Shared_Dirty`. RSS and `RssAnon` are never reclassified as private bytes. Partial split data is unavailable, and Linux private commit is not inferred from resident or anonymous memory. On Windows, working-set/peak working-set and `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage` are mapped as total/peak resident and private commit respectively; private/shared working-set split and total virtual size remain unavailable. Windows mapping has historical compile/lint evidence only, not Windows runtime evidence; it was not rerun on this daily-safety branch.

## Real inference provider

`LlamaServerProvider` implements `ModelProvider` without linking a runtime into Core. The owner supplies the server binary, GGUF and API-key file. `StdProcessBackend` spawns the server directly with argument arrays, never a shell. The pinned server argument reference is `llama.cpp` commit `80d05b1e6341d6b2c40833417e9b9ce9ea82d3b7`.

The child receives explicit model/context/port/thread arguments, one inference slot, `--metrics`, `--no-webui`, `--no-agent`, `--no-context-shift`, and, on the CPU, `--device none --gpu-layers 0 --no-op-offload`. Built-in server tools and MCP remain disabled. Stdout/stderr are captured into a bounded 16 KiB operational log with API-key redaction and per-line limits.

The provider polls authenticated loopback `/health`, then validates `/props` model path, one slot, sleeping state and context capacity. Completion requests carry bounded conversation history and tool definitions, disable thinking where supported, and require constrained Core intent output. Type-first GBNF is the default; the Legacy JSON schema remains available. Either form includes `escalate` only when `ModelRequest::allow_escalation` is true and lists only currently allowed tool names. Native `tool_calls`, abnormal finish reasons, malformed JSON, oversized output, missing timings and missing Prometheus counters are errors. Every post-attempt error enters bounded cleanup; an HTTP deadline is only a client event until direct-child exit is confirmed. `ModelManager` keeps cleanup-pending providers in aggregate accounting and retries their cleanup before reload.

The default hand-written GBNF emits the common `{"type":` prefix before branching, then requires the selected intent's fields and typed tool arguments. This avoids the branch bias measured with top-level `oneOf` variants without weakening Core's strict parser, unexpected-field rejection, independent typed argument validation or policy broker. Unsupported or ambiguous tool-schema keywords fail closed; `--legacy-intent-schema` and `--specialist-legacy-intent-schema` select the reversible single-enum JSON-schema fallback. The system prompt is deliberately short, uses independent few-shot examples and gives explicit specialist requests precedence over tool selection. French requests add an explicit same-language rule and an independent French example; English requests retain the previously validated prompt because always-on French guidance regressed the fixed English Monitor routes. If a known intent omits a required field, the provider makes at most one repair request with a dedicated JSON schema for that same intent type and, for tool calls, the selected tool's argument schema. The previous output is labelled untrusted data, both requests remain in telemetry, and a second malformed response fails closed through normal cleanup. This is bounded structured-output repair, not permission to retry a tool or escalate repeatedly.

Requests pin slot `id_slot=0` and enable prompt caching with a 64 MiB RAM bound and no disk cache by default. `--no-prompt-cache`, `--cache-ram-mib N` and specialist equivalents control reuse; residency and eviction policy remain independent. `complete` is nonstreaming by default; `complete_streaming` hands a plain answer's words on as they arrive, which the JARVIS host speaks sentence by sentence. Opt-in `measure_first_token` also uses the SSE path to measure the first actual content token, assemble and validate the final intent, and reject native tool calls or incomplete streams.

`InferenceTelemetry` records load counts/durations, turn/wall time, actual content TTFT when opted in, prompt/cache/generated/context tokens, server tokens/s, CPU utilisation where available, and cumulative `total_repairs`. Memory semantics are the explicit measurements described above rather than a single RSS-as-private value. CPU mode has zero VRAM consumption by configuration, not by measurement. `LlamaDevice::Gpu(name)` offloads to one named device and reads that process's graphics memory from Windows' own GPU performance counters; when the device or the numbers are missing, the provider falls back to the CPU. GPU Auto mode is still refused. The separate adapter's DXGI exporter must run inside the process being measured and does not automatically instrument this external server. Linux CPU container smoke measurements are recorded in `VERIFICATION.md`; Windows runtime behavior, AMD/Vulkan offload and owner-hardware measurements remain unverified.

## Hierarchical model escalation

`ModelRole::Core` is the default primary brain and `ModelRole::Specialist` is an optional on-demand brain. Role-checked builder selection prevents role swapping and specialist-only configurations. The primary is loaded on its first model turn and remains the default resident model during normal operation; this is not eager startup loading or a guarantee against pressure eviction. Provider implementations and GGUF paths remain generic, so LFM 3 1.7B can be primary without making LFM-specific assumptions in Core.

A primary model may propose exactly one bounded operation:

```json
{"type":"escalate","task":"Analyse the difficult request","reason":"complex_reasoning"}
```

Allowed reasons are `complex_reasoning`, `insufficient_context`, `low_confidence` and `repeated_failure`. These are model-declared reasons, not measured confidence or automatic quality detection. Core selects the configured specialist, permits at most one specialist attempt per turn, and applies a 30-second default escalation cooldown plus the manager's reload-attempt cooldown. Specialist and primary-fallback requests set `allow_escalation` to false, and Core independently rejects any further escalation intent.

The handoff contains the original user request, the bounded task, currently allowed tool definitions, and only the newest prior conversation messages fitting the 4 KiB default handoff budget. Persistent memory is not automatically copied to the specialist. The specialist returns the same response, no-op or typed tool-call intents and has no additional permissions. Neither model can approve its own sensitive action.

By default the specialist is unloaded after its model work and before any proposed tool is dispatched. A cleanup failure blocks that dispatch and blocks fallback while cleanup-pending usage remains visible. Tool permission/execution errors are never retried through another model because side effects may already have committed. `EscalationPolicy::unload_after_turn` can retain a specialist for subsequent resource-governed residency.

Specialist load, inference or output-parse failure can fall back once to the original primary request with escalation disabled, before any specialist tool dispatch. Success carries a user-visible notice. Cancellation, cleanup failure and tool-dispatch failure do not fall back. The next ordinary turn returns to the primary whether or not the specialist was retained.

Specialist loading and inference are refused in gaming and heavy-app states, and resource synchronization evicts specialists first. Pressure and standby block all models. Loading projects aggregate resident and VRAM estimates, while post-load/inference checks use actual optional measurements. A refused specialist falls back to the primary when safe; it never causes silent budget relaxation.

The current turn engine still executes at most one typed tool per model intent. It does not provide an autonomous multi-step tool-planning loop. One real Linux CPU Core route using the same LFM3 GGUF as a stand-in specialist is recorded in `VERIFICATION.md`; this is not evidence of broader model quality, a distinct specialist model, bilingual tool accuracy or owner-hardware behavior.

## Voice boundary

`docs/jarvis/VOICE-CONTRACT.md` defines JARVIS-VOICE-CONTRACT 1: session/audio/transcription formats, English/French identification, streaming order, backpressure, cancellation/barge-in, errors, TTS chunks and callbacks. Core accepts only final, supported-language, timestamp-valid transcripts. The voice agent owns session/segment matching and audio devices. No ASR/TTS engine is selected or included.

## Deliberate non-goals

No arbitrary OS command executor, elevation, silent destructive action, autonomous workflow, persistent capture, cloud fallback, model download, duplicate Search/Monitor/Explorer engine, or claim of Windows/AMD readiness.
