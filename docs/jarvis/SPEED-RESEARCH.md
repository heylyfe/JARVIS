# JARVIS turn-time research and prioritised plan

- Research date: 2026-12-20 UTC
- Target: Ryzen 5 9600X, Radeon RX 9060 XT 16 GB (RDNA4), 16 GB DDR5, Windows 11
- Current model/runtime path: LFM 3 1.7B GGUF through `llama-server`

## Status and scope

This is research and a measurement plan only. It does not select a specialist model, download weights or binaries, change the owner's Unsloth installation, enable GPU offload, or claim any owner-hardware result. The possible future benchmark path `benchmarks/jarvis-speed/run-speed.ps1` is a specification below, not a file created by this change.

The implementation evidence referenced here is from draft Core PR #13 at commit `409a001f3d44cc005b823adc7c6f0f80a1918599`; that implementation is not merged into `main`. Upstream API references are pinned to llama.cpp `master` commit `18e1bd7e513971330432b4d0f5b217cf5237dbc1` as of the research date. The existing real-inference measurements used release `b13541`, commit `fae5626b739704da84f9f84f4a1fc9b287a0eccd`. These are different revisions: every experiment must record and pin its actual server commit rather than assuming that current documentation describes the tested binary. [Core verification][core-verification] [Core architecture][core-architecture] [llama.cpp release b13541](https://github.com/ggml-org/llama.cpp/releases/tag/b13541)

**Evidence labels used below:**

- **Measured elsewhere:** an actual Linux CPU-container result, not an owner-PC, Windows, or AMD result.
- **Derived:** arithmetic from a released model configuration or file size, not a runtime measurement.
- **Hypothesis:** an expected benefit that must be tested on the owner PC.
- **Unverified:** no adequate evidence yet, especially for the RX 9060 XT and Windows runtime.

## Executive conclusion

The best first opportunities are operational rather than a new model architecture:

1. Keep the existing primary resident during an active interactive session, preserve specialist-first eviction, and verify the prompt cache that is already enabled by default.
2. Attack the 15 bounded repairs in the original 20-prompt evaluation with stricter per-intent grammars, while preserving the current routing and bilingual quality gates.
3. Sweep CPU threads, batch sizes and context, and verify whether the current default load mode is already mmap.
4. Only then run a correctness-gated CPU/Vulkan/flash-attention bake-off and a quantisation sweep.
5. Treat streaming, a smaller router, and speculative decoding as later experiments. They can improve perceived latency or decode throughput, but each adds integration or quality risk.

No percentage below is an owner-PC prediction. All gains are hypotheses until the benchmark in the final section passes its quality, resource and safety gates.

## Existing baseline that the experiments must beat

The current Core already has several relevant mechanisms; this plan should tune them rather than duplicate them. [Core provider][core-provider] [Core architecture][core-architecture]

| Area | Current implementation at the referenced Core commit |
|---|---|
| Primary residency | Loaded on the first model turn and may remain resident in the normal resource state; this is not eager startup loading or a guarantee against eviction. |
| Specialist | Configured independently, loaded on demand, unloaded after its model work by default, with bounded handoff, one specialist attempt, cooldowns, and return to the primary. |
| Resource policy | Default aggregate resident budget 4 GiB; specialist-first eviction; specialist inference refused in gaming/heavy-app states; pressure and standby evict all. Missing required telemetry fails closed. |
| Real provider | One `llama-server` child and one slot, authenticated loopback HTTP, explicit load/unload, bounded cleanup, strict intent parsing and independent tool policy. |
| Current real-test configuration | Official LFM3 1.7B Q4_K_M, 4 threads, 1,024 context tokens, CPU `--device none`, zero GPU layers and disabled operation offload. |
| Prompt caching | The server default is `cache_prompt=true`; Core records chat `cache_n`, but the hit rate and edited-prefix behaviour still need measurement. |
| Structured output | Core already sends `response_format` with `type: json_schema`. The first-pass schema requires only `type`; per-intent required fields and typed tool arguments are checked afterward, with at most one bounded repair. |
| Streaming | Provider requests use `stream:false`; Core returns a complete `TurnResult.response`. No raw model JSON may be sent to TTS. |
| GPU | `LlamaDevice::Auto` is refused until per-process VRAM telemetry exists. CPU mode remains the only tested real-provider mode. |

### Measured elsewhere: Linux CPU container, not owner hardware

| Measurement | Existing result |
|---|---:|
| Q4_K_M GGUF file size | 1,099,627,808 bytes (1,048.69 MiB) |
| Direct provider load | 1,186.487 ms |
| Direct normal turn | 1,947.640 ms |
| Server / wall generation rate | 19.448 / 9.242 tokens/s |
| Direct peak RSS after turn | 1,933,062,144 bytes (about 1.80 GiB) |
| Core normal turn | 3,728.345 ms |
| Core stand-in specialist turn | 11,430.025 ms |
| Sampled peak with two server processes | 3,984,252,928 bytes (about 3.71 GiB) |

The specialist run used the same GGUF as the primary with tools hidden. Its 11.43 s turn is **not** an isolated model-load measurement and must not be presented as the cost of a real specialist. RSS is not private commit, and the external two-process sum can double-count shared pages. See the [full verification record][core-verification].

The original fixed 20-prompt tool-visible evaluation finished with 20/20 correct intents, 8/8 correct tools, 8/8 valid argument sets, 7/7 correct escalation intents, but 15/20 prompts required repair and 35 completion requests were made. The expanded 28-prompt run made 43 requests with 15 repairs; the four new French response prompts and four exact PR #16 French reproductions all received French replies in the final run. These small fixed suites are regression gates, not general accuracy estimates. [Core verification][core-verification]

## 1. Keeping the model resident versus reloading

### Evidence and current behaviour

Avoiding a process launch, model mapping, buffer allocation, warmup and server readiness cycle can remove real work. The measured-elsewhere direct load was about 1.19 s, but that is only a Linux-container observation. Core already keeps the primary loaded after its first model turn in the normal state; the specialist is normally unloaded after use. [Core architecture][core-architecture] [Core verification][core-verification]

### Expected gain — hypothesis

- **Primary:** avoiding one reload can save up to one measured load/readiness cycle on turns that would otherwise reload. The container's roughly 1.1–1.2 s load is a reference point, not an owner-PC saving.
- **Specialist:** retaining it briefly may help repeated escalations, but can hurt ordinary turns through memory pressure and is contrary to the current on-demand default. Immediate specialist unload remains the baseline.
- **Resident context:** residency alone does not imply that conversation state should be retained indefinitely. Model weights and conversation/cache state have separate lifetime and privacy decisions.

### Risks

The measured-elsewhere primary approached 1.80 GiB peak RSS and a sampled primary-plus-stand-in pair approached 3.71 GiB, close to Core's 4 GiB policy budget. Owner-PC working set, private commit, pagefile activity and game performance may differ substantially. Keeping both models resident can cause eviction loops, pagefile stutter and reduced game headroom. GPU residency additionally consumes dedicated or shared graphics memory.

### Owner-PC experiment and decision

Compare, in separate scenarios:

1. Current primary residency and immediate specialist unload.
2. Primary unload after explicit idle timeouts such as 5, 15 and 60 minutes; these are experiment values, not proposed silent defaults.
3. Specialist retention for a short bounded idle period only if logs show repeated escalation within that period.
4. Pressure, gaming, heavy-app and standby transitions, proving specialist-first eviction and return to the primary.

Measure process-cold/page-cache-warm load, warm-resident turn time, working set, private working set, private/shared commit, pagefile activity, dedicated/shared DXGI usage, escalation count and reload count. Run a fixed game replay while idle-resident and during inference; record average FPS, 1% lows and frame-time p95/p99.

**Provisional recommendation:** keep one primary resident only during an active interactive session and while actual telemetry fits policy; retain the specialist on demand with immediate unload unless repeated-escalation measurements justify a bounded exception. Never relax the budget or convert unavailable memory telemetry to zero to make residency fit.

## 2. mmap, mlock and model-load behaviour

### Evidence

The current CLI documentation says `--load-mode auto` uses mmap unless a device does not support it; other modes are `none`, `mmap`, `mlock`, `mmap+mlock`, and `dio` where available. The referenced Core launch arguments do not set `--load-mode`, so the server default may already provide mmap. [CLI reference][cli] [Core provider][core-provider]

mmap can avoid copying the whole file into anonymous memory and can reuse operating-system page-cache pages. It does not make the model free: resident file-backed pages still appear in process working set/RSS, and shared pages must not be relabelled as private memory. `mlock`/`mmap+mlock` intentionally resists paging and can increase pressure on a 16 GB system.

### Expected gain — hypothesis

- If the current server is already using mmap, incremental gain from explicitly selecting `mmap` should be near zero; the value is in verifying and documenting the actual mode.
- mmap may improve process-cold load and warm-page-cache reloads, but a truly cold boot still has to read storage.
- `mlock` may reduce page faults during inference only when paging would otherwise occur; it can worsen total system responsiveness and is not a default recommendation.

### Risks and measurement

Test `auto`, explicit `mmap`, and `none` first. Test `mlock` or `mmap+mlock` only as a separately approved, reversible experiment; the benchmark script must not require elevation or change system policy. Record the server's actual device/load-mode logs, file size and hash, process-cold versus system-cold load, warm reload, major/page-fault data where available, working set/private working set/shared commit/private commit, and subsequent decode rate.

Use three distinct labels:

- **Process-cold, page-cache-warm:** new server process, same previously read GGUF; this models an ordinary Core reload.
- **Warm resident:** same server process and loaded model.
- **System-cold:** after a manual reboot or another owner-approved cold-cache procedure; the script must not drop caches or require administrator rights.

Reject any candidate that improves load time by causing paging, unbounded commit growth or game frame-time regressions.

## 3. Prompt prefix, KV/state reuse and slot caches

### Evidence

`llama-server` documents `cache_prompt=true` by default. For `/completion`, only the unseen suffix of a common prefix is evaluated; responses expose `tokens_cached` and `tokens_evaluated`. `id_slot` can pin work to a slot, and `/slots/{id}?action=save|restore|erase` manages slot state. Chat completions expose corresponding `prompt_n` and `cache_n` timings, which Core already records. The documentation warns that logits are not guaranteed to be bit-for-bit identical across batch sizes, so cache reuse can change sampled output. [Server reference][server] [Core provider][core-provider]

Current Core uses one slot and sends bounded history, so common system/tool/history prefixes may already be reused. It does not explicitly pin `id_slot`, and the actual cache-hit ratio has not been established. Repair requests alter the system and user content, potentially reducing the reusable prefix.

The server also has bounded RAM prompt caching and an experimental disk cache. Current upstream documentation says disk-cache files contain readable prompt tokens and that large reads/writes make other requests wait. For hybrid/SWA models, reuse after an edited prefix can require context checkpoints; this behaviour is version-sensitive and must be checked against the pinned build rather than assumed from transformer-only KV caching. [Server reference][server]

### LFM3 cache-size sanity check — derived, not measured

The pinned LFM3 config has 24 layers: 13 convolution, 5 sliding-window attention and 6 global-attention layers. It has 4 KV heads, head dimension 128 and a 256-token SWA window. [LFM3 config][lfm3-config] Liquid describes the same tri-hybrid mix. [LFM3 overview][lfm3-blog]

For one sequence with F16 K and V:

```text
Global-attention bytes/token
= 6 global layers × 2 (K and V) × 4 KV heads × 128 dimensions × 2 bytes
= 12,288 bytes = 12 KiB/token

SWA bytes with a 256-token window and without --swa-full
= 5 SWA layers × 2 (K and V) × 4 KV heads × 128 × 2 bytes × 256 tokens
= 2,621,440 bytes = 2.5 MiB fixed
```

| Context tokens | Derived global-attention K/V only |
|---:|---:|
| 1,024 | 12 MiB |
| 4,096 | 48 MiB |
| 16,384 | 192 MiB |
| 131,072 | 1,536 MiB (1.5 GiB) |
| 262,144 | 3,072 MiB (3 GiB) |

The 128K result is consistent with Liquid's rounded report of about 1.6 GB for a full 128K context, but it is not a runtime allocator measurement. [LFM3 overview][lfm3-blog] Convolution/recurrent state, SWA state, activations, temporary buffers, allocator padding and the selected K/V cache types are additional. `--swa-full` changes the SWA assumption. Reducing context from 4,096 to 1,024 tokens saves a derived 36 MiB of global-attention K/V, not gigabytes; context reduction alone will not remove the roughly 2 GB measured-elsewhere model footprint.

### Expected gain — hypothesis

For a reused prefix, an initial estimate is:

```text
potential prefill saving ≈ cached tokens / measured baseline prompt-processing tokens/s
```

Subtract cache lookup/restore overhead and do not count decode time as saved. Short current prompts limit the possible benefit; long system prompts, tool definitions and histories have more to gain. Cache hits can reduce TTFT without increasing decode tokens/s.

### Risks

- LFM3 is tri-hybrid: correct reuse includes recurrent/convolution and SWA state, not just ordinary transformer KV.
- Edited system prompts, tool schemas, history and repair requests can invalidate or fragment a prefix.
- One slot can thrash when conversations alternate; multiple slots multiply active state and memory.
- Slot/disk files can retain sensitive prompts and must have explicit lifetime, access-control and deletion rules.
- Current disk-cache documentation says reads/writes can block other requests; disk caching is not an initial optimisation.
- Cache reuse can change logits/output because prefill and decode batch shapes differ.

### Owner-PC experiment and decision

Start with RAM-only caching, one explicitly assigned slot, a bounded `--cache-ram`, and disk caching disabled. Compare cache off/on for:

1. Identical repeated requests.
2. Same system/tool prefix with a new final user message.
3. Edited system prompt or tool schema.
4. Alternating conversations and slot eviction.
5. Slot save/restore across a process restart, only after correctness and privacy review.
6. Specialist handoff with the minimum necessary bounded context versus excessive full-history copying.

Record raw cached/evaluated/prompt/generated/context tokens, cache-hit ratio, TTFT, total turn, save/restore bytes and latency, working set/DXGI usage, and output differences. For chat timing fields, report `cache_n / (cache_n + prompt_n)` alongside the raw values so the denominator is unambiguous. Use fixed build/backend/batch settings and greedy decoding for exact-output comparisons; elsewhere compare task quality rather than demanding bitwise equality. Include exact-prefix, edited-suffix and recurrent-state correctness cases. Any stale-context or wrong-state result blocks adoption.

## 4. Quantisation levels and quality loss

### Evidence

llama.cpp documentation states that smaller weights can shrink and speed up inference but may reduce accuracy, commonly assessed with perplexity and/or KL divergence. Its example results are not monotonic by quant name: kernel and tensor-mixture effects matter, so “lower bits” does not guarantee higher tokens/s. [Quantisation guide][quantize]

The official pinned GGUF repository offers the following relevant files. Sizes are repository object sizes, not measured RSS or VRAM. [Pinned GGUF file listing][lfm3-tree]

| File | Size | Derived relation to current Q4_K_M | Role in the experiment |
|---|---:|---:|---|
| `LFM3-1.7B-QAD-Q4_0.gguf` | 1,049,615,680 bytes (1,000.99 MiB) | 50,012,128 bytes / 47.7 MiB smaller; 4.55% smaller | First alternative candidate |
| `LFM3-1.7B-Q4_K_M.gguf` | 1,099,627,808 bytes (1,048.69 MiB) | Baseline | Current tested model |
| `LFM3-1.7B-Q5_K_M.gguf` | 1,258,663,200 bytes (1,200.35 MiB) | 14.46% larger | Higher-precision quality/speed reference, not an initial speed candidate |
| `LFM3-1.7B-Q8_0.gguf` | 1,846,238,496 bytes (1,760.71 MiB) | 67.90% larger | Optional quality reference only |

Liquid says the QAD-Q4_0 checkpoint was trained to recover accuracy lost to Q4_0 quantisation; that claim still requires JARVIS-task validation. The repository's NVFP4 file uses a separate NVIDIA Model Optimizer checkpoint and reserves NVFP4 feed-forward layers for NVIDIA Blackwell FP4 tensor cores. It is not an RX 9060 XT acceleration candidate and is excluded from the AMD bake-off. [Pinned GGUF README][lfm3-gguf]

### Expected gain — hypothesis

QAD-Q4_0 offers a modest derived file-size reduction and may reduce weight-bandwidth and load cost. The 4.55% size difference is not a promised 4.55% speedup; different kernels can dominate. Actual resident memory may fall by a different amount. Q5_K_M/Q8_0 may improve quality but are expected to cost more memory and may be slower.

### Risks and owner-PC measurement

Perplexity/KLD alone cannot detect wrong intent, invalid tool arguments, unnecessary escalation or English replies to French users. Compare QAD-Q4_0 against Q4_K_M first, with Q5_K_M as a quality reference only if useful. Keep server commit, backend, threads, batch, context, cache settings, prompt and sampling configuration fixed; verify the chat template and tokenizer rather than assuming every checkpoint is a drop-in replacement.

Measure cold/warm load, TTFT, prefill and decode tokens/s, total turn, working set/private commit, DXGI local/nonlocal usage, file hash, and quality. Quality gates include the original fixed intent/tool/argument/escalation suite, new and exact-reproduction French prompts, and a larger held-out bilingual set with normal answers, tool calls, escalation and difficult reasoning/coding. Record perplexity/KLD only as supplementary evidence. Do not download or quantise models as part of the benchmark script; the owner must supply already approved pinned files and hashes.

## 5. CPU versus Vulkan on RDNA4, including flash attention

### Evidence and limits

The Ryzen 5 9600X has 6 cores/12 threads. The RX 9060 XT 16 GB has GDDR6 and up to 320 GB/s memory bandwidth. [Ryzen specifications][ryzen] [Radeon specifications][radeon] Those figures do not prove that a small hybrid model runs faster on the GPU: kernel launch, host/device copies, unsupported operations, driver selection and CPU fallback can dominate.

Current upstream has RDNA4 cooperative-matrix and flash-attention work, but the evidence is not RX 9060 XT validation:

- PR #27952 added an int8 cooperative-matrix matmul implementation for RDNA3/RDNA4. That is code evidence, not RX 9060 XT certification. [RDNA cooperative-matrix PR][rdna4-coopmat]
- PR #31323 optimised RDNA3/RDNA4 prompt-processing flash attention and says it was tested on Strix Halo and R9700, not the RX 9060 XT. [RDNA flash-attention PR][rdna4-fa]
- Issue #34760's hardware table labels the RX 9060 XT `cm1` path “expected from source, not verified” and demonstrates why `GGML_VK_PIPELINE_STATS=flash_attn` and output checks matter. [RX 9060 XT verification caveat][rx9060-fa]
- Issue #34131 concerned an RX 9070 XT, not this owner's GPU. Its resolved root cause was an older duplicate AMD Vulkan ICD enumerating the same physical GPU and producing garbage output. It is a warning to record the selected ICD/driver and avoid hard-coded enumeration indices, not a claim that the RX 9060 XT has that bug. [Vulkan ICD/correctness issue][icd-issue]

The [Vulkan build guide][build] documents build dependencies and runtime device selection; it is not hardware certification.

Core currently refuses GPU Auto mode because per-process VRAM telemetry is unavailable. A direct server bake-off can gather evidence, but it must not silently enable GPU mode in Core. [Core provider][core-provider]

### Expected gain — hypothesis

Vulkan matmul offload could improve prefill and decode if the relevant LFM3 operations run efficiently on the RX 9060 XT. Flash attention could reduce attention memory traffic, especially for longer prompts. Only 11 of LFM3's 24 layers are global/SWA attention; the 13 convolution layers do not benefit from an attention-only optimisation. At the current 1,024-token context, flash-attention gains may be small.

No numeric speedup is claimed. CPU remains the correctness and fallback baseline.

### Required correctness gates before timing

1. Pin the server commit/build flags and GGUF hash; record Windows build, AMD driver package/version, `vulkaninfo --summary`, ICD manifest/path/version, device UUID and the exact `ggml_vulkan` device-selected log.
2. Use `--list-devices` and an owner-verified stable device selection. Do not assume `Vulkan0` always denotes the RX 9060 XT after reboot or driver changes.
3. Run the pinned `test-backend-ops` against the selected Vulkan device, including targeted matmul and attention shapes. If the test binary is unavailable, mark the gate **not run**, not passed. Official release archives may not include it.
4. Add LFM3-specific checks for head size 128, 4 KV heads, GQA, 256-token SWA, masked cells and recurrent/convolution operations. General backend tests may not cover every LFM3 graph operation.
5. Compare fixed CPU/Vulkan prompts for garbage, NaN/device-lost errors, malformed JSON, intent/tool/argument correctness and French replies. Use greedy decoding and recorded numerical tolerances where bitwise equality is not expected.
6. Capture `GGML_VK_PIPELINE_STATS=flash_attn` to prove which flash-attention path executed. `--flash-attn on` alone is not proof that the intended RDNA4 cooperative-matrix path ran.
7. Keep `--device none --gpu-layers 0 --no-op-offload` as an immediately selectable CPU fallback. Any correctness failure or missing required memory telemetry blocks Core GPU adoption.

### Timing experiment

Compare CPU against Vulkan full offload first; only if needed, test partial layer offload to reduce copies. On the same pinned build, compare `-fa off`, `auto`, and `on`, recording shader/pipeline compilation separately from warm turns. Do not delete driver or shader caches between runs.

Measure prefill and decode separately with `llama-bench` and end-to-end server/Core turns, TTFT, total turn, CPU utilisation, working set/private commit, DXGI local/nonlocal `Budget`, `CurrentUsage`, `AvailableForReservation` and `CurrentReservation`, GPU utilisation/power/temperature where available, and game FPS/frame times. [DXGI query][dxgi-query] [DXGI memory info][dxgi-info]

## 6. Thread counts, batch sizes and context size

### Evidence

The existing real-test configuration used 4 threads and 1,024 context tokens. AMD specifies 6 physical cores and 12 threads for the 9600X. [Ryzen specifications][ryzen] llama.cpp's performance guide warns that excessive threads can oversaturate the CPU and recommends starting low and increasing until a bottleneck appears; 12 is therefore not an assumed optimum. [Performance guide][perf]

The server exposes independent generation and batch thread counts, logical batch size and physical ubatch size. Larger batches can improve prompt processing while increasing temporary memory; they do not necessarily improve single-token decode. [Server reference][server] [CLI reference][cli]

### Expected gain — hypothesis

Thread/affinity tuning may improve both prefill and decode if 4 threads is not optimal for this hybrid graph. Batch/ubatch tuning primarily targets prompt processing and TTFT. Context reduction lowers allocated cache and may shorten prompts, but the derived 36 MiB global-K/V saving from 4K to 1K is modest next to the measured-elsewhere model footprint. Context reduction can also damage routing quality and is not a free optimisation.

### Owner-PC experiment

Change one factor at a time from the pinned baseline:

1. Generation threads: 4, 6, 8 and 12; add 1 and 2 as diagnostics if oversubscription is suspected.
2. Separately sweep `--threads-batch` at 4, 6, 8 and 12 while holding generation threads fixed.
3. Sweep logical batch and physical ubatch independently; record temporary/peak memory, not only steady-state RSS.
4. Test context 256, 512, 1,024, 2,048 and 4,096 only where the complete prompt, history and maximum output fit without truncation. Record rejected/truncated requests rather than treating them as faster successful turns.
5. Record Windows power plan, foreground/background load, CPU utilisation, clocks/temperature/power where available, and run order to expose thermal drift.

For each configuration report median/p95 TTFT, prefill tokens/s, decode tokens/s, wall tokens/s, total turn, peak working set/private commit, DXGI usage in GPU scenarios, repairs and all quality gates. Do not adopt a configuration that wins tokens/s by dropping required context or increasing malformed intents.

## 7. Constrained JSON/GBNF to eliminate the repair step

### Evidence and problem statement

Core already uses schema-constrained chat completions. Its first-pass schema requires only `type`; `text`, `task`, `reason`, `tool` and `arguments` are conditionally needed but not required by that first-pass schema, and `arguments` is initially just an object. Core then applies strict per-intent and typed-tool validation and makes one repair request when a known intent omits a required field. [Core provider][core-provider]

That explains why “already using JSON Schema” has not eliminated repairs. The opportunity is to constrain the **complete selected intent**, not merely JSON syntax.

The original 20-prompt run made 35 requests for 20 prompts because 15 repairs fired. Perfect repair elimination would mean 20 requests, 42.9% fewer completion requests. Across the expanded 28 prompts, 43 requests would become 28, 34.9% fewer. These are request-count upper-bound comparisons, **not** predicted turn-time reductions; prefill cache hits, different output lengths, routing and tool execution determine actual latency. [Core verification][core-verification]

### Implementation options to compare

1. **Current baseline:** loose first-pass JSON Schema plus Core validation and one bounded repair.
2. **Hand-written GBNF:** complete alternatives for `response`, `noop`, `tool_call` and permitted `escalate`, with each alternative requiring its own fields and selected tool arguments. Generate narrow tool grammars from the existing typed definitions rather than creating a second authority.
3. **LLGuidance JSON Schema:** complete `oneOf`/conditional variants with explicit `additionalProperties:false`, if the pinned build supports the exact schemas. LLGuidance requires Rust at build time and reports unsupported schemas instead of silently ignoring keywords. [LLGuidance][llguidance]
4. **Two-phase fallback:** a constrained intent-type request followed by a deterministic full-schema request. This can improve validity but adds a completion to every turn and is acceptable only if measured end-to-end latency and quality win.

The C++ JSON-Schema converter supports only a subset of JSON Schema; unsupported features can be skipped silently, and mixing `properties` with `anyOf`/`oneOf` is a documented limitation. The schema constrains output but is not injected into the prompt, except for tool-calling schemas. [Grammar guide][grammars] LLGuidance differs in defaults and error behaviour; its documentation says unsupported-schema errors are printed to stderr and generation continues, so Core must prevalidate or detect such failures and must never silently accept an unconstrained fallback. [LLGuidance][llguidance]

### Expected gain — hypothesis

The largest realistic near-term win is avoiding a second prefill/decode request on the 15 repaired original prompts. Better constraints may also reduce generated tokens spent on unused fields. Grammar compilation and token-mask computation add CPU cost, and complete alternatives can bias a small model toward one branch; previous prompt/schema changes in the fixed evaluation have already caused routing regressions.

### Risks and quality gates

- Do not relax Core's independent parser, typed argument validation, permission broker or confirmation lifecycle.
- Do not allow grammar output to select a provider, approve an action or bypass escalation restrictions.
- Measure grammar conversion/compile time, first-request mask overhead, steady-state mask overhead, branch bias, output tokens, cache hits, repairs and total requests.
- Preserve at least the current fixed-gate results: 20/20 intent, 8/8 tool, 8/8 valid arguments, 7/7 escalation, 4/4 new French replies and 4/4 exact PR #16 French replies. Then require acceptable results on a larger held-out bilingual suite.
- Validate converted grammars with the pinned validator and tests for unsupported keywords. A lower repair rate with worse intent/tool/language quality is a failed experiment.

## 8. Smaller routing model plus a larger on-demand specialist

### Evidence and architectural constraint

Core already has a deterministic bilingual router before model interpretation, a configurable primary/specialist registry, bounded context handoff, one specialist attempt, cooldowns, specialist-first eviction and return to the primary. The owner-selected architecture keeps LFM 3 1.7B as the default primary brain; a specialist must not become the permanent primary. [Core architecture][core-architecture]

No smaller router or distinct specialist GGUF has been selected or tested. Adding another model also adds weight residency, load time, context duplication and another quality failure point.

### Expected gain — hypothesis

A smaller intent classifier could avoid invoking LFM3 on some model-routed turns, while a larger specialist could improve difficult tasks. However, the deterministic router already handles known routes, and LFM3 also generates normal responses. A tiny router therefore cannot replace the whole primary without a separate response path or an explicit architecture change.

For escalations, specialist load and handoff may exceed any decode-time saving. The relevant metric is total user-visible turn time, not specialist tokens/s alone.

### Risks and owner-PC experiment

Test this only after the cheaper measures, and only with owner-supplied pinned candidates:

- Keep LFM3 as primary; optionally evaluate a small classifier solely for a narrowly defined route while retaining LFM3 for responses.
- Compare current deterministic routing plus LFM3 against the candidate on the same held-out set.
- Include specialist cold load, context handoff, inference, unload, fallback and the next ordinary primary turn in end-to-end timing.
- Measure false tool calls, missed escalations, unnecessary escalations, repair rate, fallback/reload loops, bilingual quality, aggregate RAM/VRAM and gaming impact.
- Preserve one specialist attempt, no specialist-to-specialist escalation, independent policy/confirmation, minimal necessary handoff, gaming refusal and specialist-first eviction.

Do not adopt two resident models if their combined latency, memory or quality is worse than one well-tuned LFM3 primary with an on-demand specialist.

## 9. Streaming first tokens into TTS

### Evidence

`llama-server` supports streaming chat/completion responses, including server-sent events. [Server reference][server] Current Core deliberately requests `stream:false`, parses a complete JSON intent, enforces policy, executes/verifies any tool, and only then returns a complete response string. [Core provider][core-provider] [Core orchestration][core-orchestration]

Raw intent JSON cannot be spoken: it may contain a tool call or escalation that has not passed validation and permission checks. Even an apparent `response` prefix must not become audible action text until the route is known to be safe.

### Safe designs to evaluate

1. **Deterministic text first:** stream sentence-sized chunks for deterministic refusals, confirmations and verified tool-result responses. This requires no model streaming and carries no model-tool risk.
2. **Known plain-response route:** when a deterministic route or completed intent has already established that no tool/escalation is involved, use a separate plain-text response-generation phase and stream that phase to the Voice-owned sentence segmenter/TTS interface.
3. **Incremental intent parsing, later only:** a specialised parser could validate a complete `response` route and then incrementally decode the JSON string for TTS. This is complex around escapes, malformed suffixes and cancellation and is not the first recommendation.

Tool calls still require a complete validated intent, independent policy and any required confirmation before execution. Never speak a proposed action as though it succeeded. Tool-result summarisation, if added later, is a separate plain-response phase after verified execution.

### Expected gain — hypothesis

Streaming can reduce **first-audio latency** by overlapping the remaining decode with sentence segmentation and TTS, even when total generation time is unchanged. A second response-generation request can instead increase total latency. The potential saving is the portion of decode/TTS pipeline overlapped after the first safe sentence, not the whole turn.

### Risks and measurement

Measure first token, first safe sentence, first audio, total turn, audio queue depth, interruption latency and total requests. Test English/French sentence boundaries, abbreviations, streaming UTF-8/JSON errors, malformed/partial utterances, backpressure, cancellation/barge-in, child cleanup and context recording. On cancellation, stop TTS immediately, bound/discard queued audio, cancel inference through the existing bounded cleanup path, and mark interrupted context explicitly rather than appending a fictitious complete answer. Only final, supported-language transcripts may trigger actions, unchanged from the voice contract.

## 10. Speculative decoding

### Evidence

llama.cpp supports draft-model and draftless/n-gram speculative methods. A small draft proposes multiple tokens and the target verifies them in a more efficient batch; benefit depends on acceptance and relative draft/target cost. Current upstream exposes draft, accepted-token and verification counters in server metrics. [Speculative decoding][speculative] [Server reference][server]

No LFM3-compatible draft has been selected or verified for this repository. LFM3's 128K vocabulary and tri-hybrid architecture make “use any smaller instruct model” an unsafe assumption. N-gram methods need no draft weights but depend on repeated sequences and may have low acceptance on short JSON intents and varied natural responses.

### Expected gain — hypothesis

High acceptance could improve decode tokens/s and total turn time. Low acceptance, an incompatible draft, extra memory bandwidth or verification overhead can make generation slower. A second resident draft also competes with the primary, specialist and games for the same 16 GB RAM/RX 9060 XT resources.

### Risks and owner-PC experiment

First test a pinned draftless/n-gram method only if the selected server build supports it; then consider a draft only after tokenizer/architecture compatibility is proven. Sweep draft length rather than assuming the maximum is best. Use greedy sampling for exact-output comparisons because upstream warns that stochastic CPU and backend sampling can select different tokens even with a fixed seed. [Speculative decoding][speculative]

Record draft tokens, accepted tokens, acceptance overall and per position, verification count, TTFT, prefill/decode/wall tokens/s, total turn, output/quality differences, CPU utilisation, working set/private commit and DXGI usage. Reject the method if median total turn does not improve, p95 regresses materially, quality changes, or resource pressure increases. Speculative decoding remains last in the plan.

## Ranked implementation and measurement plan

The following order maximises learning per unit of risk. “Adopt” means a later reviewed Core change, not something done by this research PR.

| Rank | Work | Why now | Adoption gate |
|---:|---|---|---|
| 1 | Pin baseline; verify residency, mmap and existing prompt-cache behaviour; add complete telemetry | Establishes whether apparent optimisations already exist and prevents false comparisons | Reproducible hashes/config; complete required memory telemetry; fixed quality suite passes |
| 2 | Keep one interactive primary resident; bounded RAM/exact-prefix state reuse; specialist remains on demand | Highest-confidence avoidance of repeated load/prefill with no new model | Better median/p95 turn time without paging, stale state, budget or gaming regressions |
| 3 | Compare complete-intent GBNF/LLGuidance schemas against current schema plus repair | 15 repairs in the original 20-prompt run are a concrete avoidable cost | Fewer requests/repairs with no intent, tool, argument, escalation, French or safety regression |
| 4 | Sweep generation/batch threads, batch/ubatch and sufficient context | Cheap configurable wins; identifies CPU oversubscription and prefill bottlenecks | Quality and context completeness preserved; peak memory and p95 acceptable |
| 5 | CPU/Vulkan bake-off; flash attention only after pinned RX 9060 XT path and output proof | Potentially large gain but current hardware evidence and Core VRAM telemetry are insufficient | All correctness gates pass; selected ICD/path logged; DXGI telemetry complete; CPU fallback retained |
| 6 | QAD-Q4_0 versus Q4_K_M; optional Q5_K_M quality reference | Modest derived footprint reduction and possible decode win | Task-level bilingual/tool quality and resource gates pass; no assumption from file size alone |
| 7 | Stream only known plain/deterministic responses into Voice-owned TTS | Improves perceived latency without speaking raw intent JSON | First-audio improves without total-turn, cancellation, context or tool-safety regression |
| 8 | Optional smaller router plus larger on-demand specialist | Could help only after routing/escalation costs are measured | Owner architecture approval; end-to-end win including load/handoff; no loops or quality loss |
| 9 | Draftless then compatible-draft speculative decoding | Acceptance and LFM3 compatibility are uncertain; extra residency can hurt | Accepted-token and end-to-end metrics prove a win with identical acceptable quality |

### Proposed default decision thresholds

These are decision rules to fix **before** seeing candidate results, not measured findings:

- For ordinary optimisations, require at least a 10% median end-to-end turn-time improvement and no more than a 5% p95 regression, unless the owner changes the threshold before the run.
- For streaming, require at least a 20% median first-audio improvement and no more than a 10% total-turn regression.
- Any drop on the fixed intent/tool/argument/escalation/French safety regression set blocks automatic adoption. Held-out quality changes must be reported with sample sizes and reviewed rather than hidden by average tokens/s.
- Required telemetry must be present and within active policy. Unknown values remain unknown, never zero. Any unapproved tool execution, stale-context reuse, cleanup failure or unrecoverable output-correctness failure blocks adoption.
- Roll back to the pinned baseline configuration after any failed gate; do not average away a failing scenario.

## Benchmark script specification — not implemented

Possible future path: `benchmarks/jarvis-speed/run-speed.ps1`. This PR intentionally creates no script.

### Inputs and safety boundaries

The future script should require explicit parameters for:

- Separate owner-supplied pinned `llama-server` path, optional pinned `llama-bench`/`test-backend-ops` paths, GGUF path, API-key file, expected SHA-256 hashes, output directory, loopback port and verified Vulkan device identity where applicable.
- Scenario name, process-cold run count (default 5), warm-resident run count (default 20), and an explicit opt-in for any exceptional `mlock` or slot/disk-cache scenario.

It must:

- Perform no downloads, model conversion, driver changes, package installation, elevation, cache deletion or Unsloth discovery/modification. Require a separate JARVIS runtime path rather than defaulting to any Unsloth directory.
- Verify expected hashes before launch and record actual hashes, sizes and paths in redacted metadata. Refuse a mismatch.
- Check that the output location is writable and has sufficient free space; write raw results only to an owner-selected ignored/local results directory, never into Git.
- Bind only to an explicit loopback address, use the API-key file without printing it, disable web UI/agent/built-in tools, and use fixed argument arrays rather than model-generated shell text.
- Disable tools for pure inference benchmarks. Core integration scenarios use mock/read-only adapters and the independent policy broker; no destructive action is needed for speed measurements.
- Capture bounded, redacted logs. Do not record API keys, credentials, raw personal prompts or unnecessary canonical user paths.
- Stop the direct child in `finally`, use bounded kill/wait and report cleanup failure and any remaining process explicitly. Do not claim cleanup from an HTTP timeout alone.
- Leave driver/shader caches and unrelated files untouched. Record first-run shader compilation separately.

### Scenario design

Use one-factor-at-a-time scenarios from a single pinned baseline; do not run an unmanageable full factorial. Suggested scenario families:

| Family | Comparisons |
|---|---|
| Baseline | Current Q4_K_M, CPU, 4 threads, 1,024 context, one slot, current prompt/schema |
| Residency | Warm resident versus process-cold/page-cache-warm reload; explicit idle/pressure/gaming transitions |
| Load mode | `auto`, `mmap`, `none`; `mlock` only by separate approval |
| Prompt/state cache | Off/on, identical prefix, edited suffix, edited system/tools, alternating conversations, approved save/restore |
| CPU scheduling | Generation threads 4/6/8/12, diagnostic 1/2; batch threads separately; batch/ubatch separately |
| Context | 256/512/1,024/2,048/4,096 with truncation and quality checks |
| Quantisation | QAD-Q4_0, Q4_K_M, optional Q5_K_M reference; identical runtime settings |
| Backend | CPU, Vulkan full offload, then partial offload only if needed; `-fa off/auto/on` separately |
| Structured output | Current schema, complete-intent GBNF, LLGuidance, optional two-phase fallback |
| Streaming | Complete response versus safe plain/deterministic sentence streaming |
| Hierarchy | Current LFM3 primary/on-demand specialist versus explicitly selected candidates only |
| Speculative | Off, supported draftless method, then verified compatible draft and draft lengths |

Discard one warmup per fresh process. Randomise scenario order within blocks to reduce thermal/order bias. Report median, p95, spread and sample count; include raw run-level data so outliers and failed runs remain visible. Use at least 5 process-cold and 20 warm-resident repetitions as the default starting point, increasing runs when variance makes the proposed decision threshold indistinguishable. System-cold runs require a separate manual cold-boot procedure and must not be labelled as ordinary process reloads.

### Required metadata

Record before each block:

- Windows version/build, power plan, RAM capacity and actual DIMM/channel/speed configuration.
- CPU model, GPU model, AMD driver package/version, Vulkan loader/ICD paths and versions, device UUID and selected device log.
- llama.cpp commit, release/build number, binary SHA-256, build flags and backend list.
- GGUF repository/revision, filename, quantisation, size and SHA-256; chat template/tokenizer identity where exposed.
- Threads, batch threads, batch/ubatch, context, slots, load mode, mmap/mlock, flash attention, cache RAM/disk/slot settings, K/V cache types, offload/layer flags and sampling seed/temperature.
- Core commit and prompt/schema versions for end-to-end scenarios.
- Background workload, game replay/version/settings and thermal/power conditions for gaming scenarios.

### Required measurements

| Category | Measurements |
|---|---|
| Latency | Server readiness/load, prefill, TTFT, first safe sentence, first audio, total Core turn, specialist load/handoff/unload, next-primary turn, save/restore and bounded cleanup |
| Throughput | Server prefill/decode tokens/s, wall tokens/s, generated tokens, requests per completed user turn |
| Tokens/cache | Prompt, cached, evaluated, generated and total context tokens; raw cache-hit numerator/denominator; truncation; repair count; escalation/reload/fallback counts |
| CPU | Process and system utilisation, thread count, power/clocks/temperature where available |
| Windows process memory | Working set and peak, private working set, private commit, shared commit and virtual/commit data where available; unavailable values explicit |
| Graphics memory | Per-process/per-adapter DXGI local and nonlocal `Budget`, `CurrentUsage`, `AvailableForReservation`, `CurrentReservation`; dedicated/shared names mapped explicitly rather than inferred |
| Gaming | Average FPS, 1% lows, frame-time p95/p99, stutter and concurrent JARVIS memory/GPU usage |
| Quality | Intent, tool, argument, escalation, plain-answer, French-language, held-out task quality, malformed output, repair and unsafe-proposal counts |
| Speculative | Draft tokens, accepted tokens overall/per position, verification count and acceptance rate |

`PROCESS_MEMORY_COUNTERS_EX2` distinguishes working set, private working set, private commit and shared commit; these are not interchangeable. [Windows memory counters][psapi] DXGI reports local/nonlocal segment-group information, not a single generic “VRAM” number. [DXGI query][dxgi-query] Microsoft also documents incorrect dedicated-GPU process counters on affected systems; cross-check suspicious values with Task Manager's Performance pane or WPR/WPA and mark discrepancies rather than publishing false precision. [Microsoft counter caveat][gpu-counter-caveat]

### Output and reproducibility

Write one machine-readable run record per turn plus a scenario summary containing configuration hashes, raw values, median/p95/spread, failures and quality results. A future report should link every summary row to its raw run IDs and exact command/configuration. Mock or scripted-provider results must be labelled separately and never included in real-model tokens/s or memory comparisons.

## Sources

- Core evidence: [verification][core-verification], [architecture][core-architecture], [provider][core-provider] and [orchestration][core-orchestration].
- llama.cpp: [server][server], [CLI][cli], [build][build], [performance][perf], [grammars][grammars], [LLGuidance][llguidance], [speculative decoding][speculative] and [quantisation][quantize].
- RDNA4 evidence: [cooperative-matrix PR][rdna4-coopmat], [flash-attention PR][rdna4-fa], [RX 9060 XT caveat][rx9060-fa] and [ICD/correctness issue][icd-issue].
- LFM3: [pinned config][lfm3-config], [pinned GGUF README][lfm3-gguf], [pinned file listing][lfm3-tree] and [Liquid's overview][lfm3-blog].
- Hardware and Windows telemetry: [Ryzen 5 9600X][ryzen], [RX 9060 XT][radeon], [DXGI query][dxgi-query], [DXGI memory info][dxgi-info], [process memory counters][psapi] and [GPU counter caveat][gpu-counter-caveat].

[core-verification]: https://github.com/heylyfe/LyfeOS/blob/409a001f3d44cc005b823adc7c6f0f80a1918599/docs/jarvis/VERIFICATION.md
[core-architecture]: https://github.com/heylyfe/LyfeOS/blob/409a001f3d44cc005b823adc7c6f0f80a1918599/docs/jarvis/ARCHITECTURE.md
[core-provider]: https://github.com/heylyfe/LyfeOS/blob/409a001f3d44cc005b823adc7c6f0f80a1918599/apps/jarvis/src/llama_server.rs
[core-orchestration]: https://github.com/heylyfe/LyfeOS/blob/409a001f3d44cc005b823adc7c6f0f80a1918599/apps/jarvis/src/core.rs
[server]: https://github.com/ggml-org/llama.cpp/blob/18e1bd7e513971330432b4d0f5b217cf5237dbc1/tools/server/README.md
[cli]: https://github.com/ggml-org/llama.cpp/blob/18e1bd7e513971330432b4d0f5b217cf5237dbc1/tools/cli/README.md
[build]: https://github.com/ggml-org/llama.cpp/blob/18e1bd7e513971330432b4d0f5b217cf5237dbc1/docs/build.md
[perf]: https://github.com/ggml-org/llama.cpp/blob/18e1bd7e513971330432b4d0f5b217cf5237dbc1/docs/development/token_generation_performance_tips.md
[grammars]: https://github.com/ggml-org/llama.cpp/blob/18e1bd7e513971330432b4d0f5b217cf5237dbc1/grammars/README.md
[llguidance]: https://github.com/ggml-org/llama.cpp/blob/18e1bd7e513971330432b4d0f5b217cf5237dbc1/docs/llguidance.md
[speculative]: https://github.com/ggml-org/llama.cpp/blob/18e1bd7e513971330432b4d0f5b217cf5237dbc1/docs/speculative.md
[quantize]: https://github.com/ggml-org/llama.cpp/blob/18e1bd7e513971330432b4d0f5b217cf5237dbc1/tools/quantize/README.md
[rdna4-coopmat]: https://github.com/ggml-org/llama.cpp/pull/27952
[rdna4-fa]: https://github.com/ggml-org/llama.cpp/pull/31323
[rx9060-fa]: https://github.com/ggml-org/llama.cpp/issues/34760
[icd-issue]: https://github.com/ggml-org/llama.cpp/issues/34131
[lfm3-config]: https://huggingface.co/LiquidAI/LFM3-1.7B/blob/40ebe0aa6662c9d40389c2f5d565b6a2c6aebacd/config.json
[lfm3-gguf]: https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/blob/cd0c74c575b5c416f3011b5b4c298077f26ca8c2/README.md
[lfm3-tree]: https://huggingface.co/api/models/LiquidAI/LFM3-1.7B-GGUF/tree/cd0c74c575b5c416f3011b5b4c298077f26ca8c2?recursive=true&expand=false
[lfm3-blog]: https://www.liquid.ai/blog/lfm3
[ryzen]: https://www.amd.com/en/products/processors/desktops/ryzen/9000-series/amd-ryzen-5-9600x.html
[radeon]: https://www.amd.com/en/products/graphics/desktops/radeon/9000-series/amd-radeon-rx-9060xt.html
[dxgi-query]: https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/nf-dxgi1_4-idxgiadapter3-queryvideomemoryinfo
[dxgi-info]: https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/ns-dxgi1_4-dxgi_query_video_memory_info
[psapi]: https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex2
[gpu-counter-caveat]: https://learn.microsoft.com/en-us/troubleshoot/windows-client/performance/gpu-process-memory-counters-report-wrong-value
