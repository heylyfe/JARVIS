# JARVIS voice milestone report

Date: 2026-12-20

- Voice branch: `vibe/jarvis-voice-ab58a0` (session branch convention).
- Voice draft PR: [heylyfe/LyfeOS#14](https://github.com/heylyfe/LyfeOS/pull/14).
- Core PR inspected read-only: [heylyfe/LyfeOS#13](https://github.com/heylyfe/LyfeOS/pull/13), current head `e6c954c675d8f547aa5bcb0ab98337b929d7b5b6`.
- Windows CI PR inspected read-only: [heylyfe/LyfeOS#15](https://github.com/heylyfe/LyfeOS/pull/15), head `7580589364eeca1e7075d63f3ef14078f346fbce`.
- Repository: `heylyfe/LyfeOS`.

No work was done on `main`, no existing branch was overwritten, no force-push/merge was performed, and no Core/PR #13 or PR #15 file was modified. Approved pinned models/clips and locked Cargo dependencies were downloaded during the follow-up; all models, clips and generated media remain in ignored `target/` storage, not Git. No system package was installed.

## Latest follow-up: push-to-talk, synthetic commands, and bounded barge-in

- `PipelineConfig` retains push-to-talk as its default. Microphone `voice-demo` now uses an Enter-toggle console button: Enter starts, the next Enter ends the utterance, and `q` quits. Wake-word mode remains optional; `--continuous` explicitly opts out. Offline file/generated demos remain continuous so scripted evaluation does not depend on console timing. This is a demo button, not a global hotkey or production UI.
- Scripted audio proves that pre-press/post-release audio is discarded and exactly one utterance reaches ASR/Core/TTS. A second scripted test releases the first push-to-talk utterance, holds playback open, and requires a second push-to-talk press to obtain cancellation acknowledgement within 250 ms. The demo default is 100 ms and exposes `barge_in_stops`, total/max microseconds, and `barge_in_timeouts`. These measure provider acknowledgement, not acoustic/WASAPI buffer-drain latency.
- Speech-queue generation validation and active-worker registration now share a lock, closing the interruption/start race. Interruption waits for the invalidated active generation without waiting for newer speech. A gated-output regression proves an acknowledgement deadline returns `timeout`; all 11 process integration and descendant-tree tests still pass on Linux.
- The reproducible benchmark configuration can explicitly regenerate corpus WAVs through a real TTS worker and reject pinned-hash mismatches. No Python, GPU, model download, or GPL code was added to the default crate.
- Forty original command texts (20 English/20 French) were synthesized using real eSpeak NG and passed to real TinyASR. **This synthetic round trip failed operationally:** 39 empty-final provider errors and one measured hypothesis. Exact match is 0/40. A separately labelled diagnostic scores empty finals as empty hypotheses, yielding mean WER 0.983333 overall, 0.966667 English, and 1.0 French. The only non-empty result is `en-20`, `Stop speaking out...` for `Stop speaking now.` (WER 0.333333). These are not independent/natural-speech accuracy estimates; raw errors and the scoring convention are preserved in both JSON files.
- [The Windows assessment](JARVIS-VOICE-WINDOWS.md) now has an explicitly **UNRUN** owner script for native build/tests, device enumeration, English/French push-to-talk, physical speaker output, and physical barge-in, with expected events/metrics and exact artifacts to paste back. No Windows runtime claim is made.

Full commands and evidence: [benchmark protocol](../benchmarks/voice/README.md), [raw synthetic report](../benchmarks/voice/results/linux-synthetic-commands.json), and [labelled synthetic summary](../benchmarks/voice/results/linux-synthetic-commands-summary.json).

## Follow-up: French accuracy and process-tree cleanup

### French settings investigation

The same eight pinned clips and GPL-pinned models were used for every comparison. Finished beams 1/4/8/16 and streaming beam/`low_cpu`/`decode_rtf` variants were screened, followed by five measured repetitions plus one excluded warmup for the baseline and strongest challenger. No alternate model was validated because the upstream inventory API was rate-limited after one retry.

| Metric | Before: finished beam 4 | Challenger: streaming beam 1, low CPU |
|---|---:|---:|
| French mean WER | 0.179960 | 0.167460 |
| French exact-match rate | 0 | 0 |
| French wall p50 / p95 | 614.777 / 849.076 ms | 1,664.638 / 2,717.066 ms |
| Overall mean WER | 0.117758 | 0.111508 |
| Sampled CPU total, 40 trials | 26,260 ms | 71,140 ms |

The small WER movement changes only one clip from 0.25 to 0.20; principal proper-name errors remain and exact match does not improve. **The default remains finished beam 4 with two threads.** Streaming now exposes `--low-cpu true|false` and `--decode-rtf <positive-finite>` with unchanged defaults (`true`, `0.1`) for further evaluation. Full evidence and per-clip transcripts are in [the French accuracy report](JARVIS-VOICE-FRENCH-ACCURACY.md) and `benchmarks/voice/results/french-*.json`.

### Process-tree cleanup

`services/voice/src/process_tree.rs` is now shared by canonical connections and legacy one-shot adapters. Unix workers start in dedicated process groups and cleanup signals the group; Windows workers use Job Objects with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, followed by direct-child kill/wait as a fallback. Normal process exit and connection drop are covered as well as cancellation and timeout.

Eleven process integration tests now include six descendant-tree cases spanning canonical cancellation/timeout/drop and legacy cancellation/timeout/normal exit. **All 11 passed on Linux**, and no fixture processes remained afterward. The same tests compile for MSVC; Windows Job Object runtime behavior, nested-job restrictions, and linking remain unverified. `windows-sys 0.61.2` and transitive `windows-link 0.2.1` license texts were added to the preserved notices.

## Actual implementation

### Voice pipeline and real providers

- Native Rust crate in `services/voice` with exact dependency versions and a committed lockfile.
- WAV I/O, optional pure-Rust FLAC/Ogg Opus decoding, PCM conversion, mono downmixing, streaming resampling and bounded buffering. File input downmixes stereo before chunking.
- Energy VAD, pre-roll, segmentation, short-noise rejection and maximum-duration splitting.
- Object-safe ASR/TTS/wake/audio interfaces, continuous/push-to-talk/wake capture, structured events/errors, metrics and mock Core fallback.
- **Real ASR:** TinyASR 0.1.0 now lives in `services/voice-tinyasr` and runs as `tinyasr-worker`. It supports streaming and finished-recording modes, word timings, separate pinned English/French models, explicit `LanguageAsrRouter`, cooperative cancellation and visible language/empty-final errors. Local `auto` is rejected because no language-identification model is configured.
- **Real TTS:** eSpeak NG 0.3.0 now lives in `services/voice-espeak` and runs as `espeak-ng-worker`. It provides compile-time English/French data, temporary local data extraction, 22,050 Hz mono non-silent PCM, incremental synthesis callbacks and cancellation checks. It is robotic/formant synthesis; no naturalness/intelligibility claim is made.
- Native-process ASR/TTS adapters retain direct argument arrays, no implicit shell, timeout/cancellation, capped output and temporary cleanup for one-shot integrations.
- Rustpotter 3.0.2 wake adapter; compiled but not run with a real wake model.
- Bounded segment/speech queues apply backpressure. Partial and UI-only wake/segment events do not go to the legacy Core adapter.
- Optional CPAL 0.18.2 input/output with stable device IDs and name fallback. Windows MSVC compile checks pass; physical audio remains unverified.

### GPL isolation and canonical process transport

The default `lyfe-voice` crate no longer has `tinyasr-provider` or `espeak-ng-provider` features, modules, or dependencies. Its default normal/build tree has 22 packages and no GPL packages. Each GPL provider has a separate manifest, lockfile, binary, dependency tree and SBOM. Core can use the canonical contract without linking either GPL implementation. Process separation is not presented as a legal avoidance strategy.

`src/core_contract/process.rs` adds GPL-free `ProcessSpeechToText` and `ProcessTextToSpeech` clients plus stdio worker servers. The transport provides:

- `JARVIS-VOICE-CONTRACT 1` protocol and request-ID validation;
- canonical commands/events/errors over JSONL, with a 16 MiB frame cap;
- immediate streaming-event forwarding and per-response flushes;
- request deadlines, external cancellation, process-tree kill/wait, and partial-spawn cleanup;
- explicit one-shot worker modes for the existing file demo/benchmark adapters.

Provider stdio is not authenticated general Core IPC or a sandbox; native Windows process-tree behavior remains unverified.

### Canonical Core contract and closed boundary gaps

`src/core_contract.rs` and `core_contract/{asr,tts,process}.rs` mirror PR #13's `JARVIS-VOICE-CONTRACT 1` structures and typed STT/TTS boundaries. PR #13's structural contract is canonical; legacy voice `1.0.0` envelopes remain UI/provider diagnostics. Canonical languages are `unknown/en/fr`; local `auto` must be resolved or rejected.

The compatibility report was re-run against current Core head `e6c954c`. `VOICE-CONTRACT.md`, `voice.rs`, `input.rs`, `cancellation.rs`, and `error.rs` are byte-identical at `bac868a`, `8b8b680`, and `e6c954c`; the only inspected difference from `bac868a` is Core's Windows `null_mut()` fix in `adapters.rs`. Later Core inference/resource changes do not alter this contract.

Closed voice-side gaps:

- `ContractError`/`ErrorCategory` round-trip canonical `timeout`, `busy`, and `cancelled` categories; cross-process regressions cover worker busy, deadlines, and active/external cancellation.
- `CancellationToken::from_check` maps Core-style external token checks through an explicit closure. This is not a direct Core `CancelToken` build.
- `TtsProvider::synthesize_streaming` and `ChunkConverter` incrementally convert/resample PCM. Complete-only providers retain a one-chunk fallback.
- The eSpeak canonical worker flushes each chunk. A delayed-worker regression proves first audio arrives at least 300 ms before a later chunk; another regression checks sample equivalence with complete synthesis.

Direct Core compilation, actual `CancelToken`/`CoreError` adaptation, duplicate-final tracking, per-session Core callback serialization, authenticated IPC, native Windows process-tree verification and physical playback stop remain open. The latest follow-up adds scripted bounded barge-in, but not physical playback verification. Incremental worker chunks are not a physical first-audio measurement.

### Reproducible evaluation and packaging

- `src/benchmark.rs` and `src/bin/voice-bench.rs` record configuration, hardware, model/audio hashes and sizes, per-trial latency/WER/exact match/RTF/resources, nearest-rank aggregates and machine-readable JSON.
- `benchmarks/voice/fetch-assets.sh` explicitly downloads and verifies pinned assets, dataset row offsets/IDs, and hashes; existing assets can be reverified offline. Temporary signed URLs are not committed or printed.
- The real corpus now has **eight clips**: four English from four speakers and four French from two speakers, all small CC BY 4.0 assets with pinned hashes and attribution.
- `benchmarks/voice/generate-inventory.sh` regenerates default and worker-specific host normal/build trees and sanitized SBOMs. Default: 22 packages/no GPL; TinyASR worker: 30; eSpeak worker: 31. These are not binary-specific distribution manifests.
- Available direct-crate notices are preserved under `services/voice/notices/` with SHA-256 verification. Missing eSpeak/Opus/Silero/model notices remain distribution blockers.

## Benchmark audit fixes

- Centralized `Duration`→millisecond conversion. A regression proves 294 ns = `0.000294 ms`; a delayed-ASR regression proves a 2 ms sleep reports at least 2 ms.
- Corrected JSON `_ms` labels and Unix-ms creation time; pinned nearest-rank p0/p50/p95/p100, clamping and even-sample behavior.
- First-partial latency uses the first non-empty hypothesis.
- ASR/wake trials record audio duration and RTF.
- Duplicate model paths are deduplicated; eSpeak reports four embedded crate archives totaling 1,512,171 bytes.
- Real isolated-worker ASR/TTS results are clearly separated from fixed-transcript/tone self-tests and file demos using mock Core/output.

## Verification executed

| Command / check | Final result |
|---|---|
| Default `cargo build --locked --all-targets` and `cargo check --locked --all-targets` | Passed |
| Default `cargo test --locked --all-targets` | **54 library + 11 process integration tests passed; 0 failed** |
| `cargo test --locked --all-targets --features corpus-codecs,rustpotter-provider` | **55 library + 11 process integration tests passed; 0 failed** |
| Scripted push-to-talk/barge-in and gated timeout regressions | Passed; active scripted playback acknowledged interruption within the 250 ms test bound; stop metrics and zero timeouts checked |
| Release `voice-bench --config synthetic-commands.config.json` | All 40 pinned WAV hashes regenerated identically; **1 measured/39 empty-final errors, 0/40 exact match**; labelled empty-hypothesis diagnostic WER 0.983333 overall / 0.966667 English / 1.0 French |
| `benchmarks/voice/summarize-synthetic-commands.sh` | Passed; `bash -n`, JSON/count assertions, summary reproducibility, and all 40 audio hashes passed |
| Release offline `voice-demo --language en` smoke test | Passed; 1/1 segment, 0 errors/drops/cancellations, new barge-in metrics present and zero without active speech |
| `cargo test --locked --test process_contract -- --test-threads=1` | **11 passed**, including six worker → child → grandchild cleanup cases; no fixture processes remained |
| TinyASR worker `cargo test --locked --all-targets` | Passed; real-asset test ignored without explicit assets |
| TinyASR real canonical test with explicit pinned model/VAD/audio | **Passed** from `services/voice-tinyasr` using `../../target/...` paths; an initial root-relative invocation failed with `Disconnected` because the test working directory resolves those paths differently |
| eSpeak worker `cargo test --locked --all-targets` | **2 provider + 1 real canonical streaming test passed** |
| Default MSVC `cargo check --locked --target x86_64-pc-windows-msvc --all-targets` | Passed; compile-check only |
| Default MSVC check with `native-audio,corpus-codecs,rustpotter-provider` | Passed; compile-check only |
| Both worker MSVC `--all-targets` checks | Passed; compile-check only |
| `cargo check --locked --all-targets --features native-audio` on Linux | **Blocked** in `alsa-sys 0.4.0`: `pkg-config`/ALSA metadata absent; voice CPAL code not compiled by this command |
| Real release `voice-bench --config real-speech.config.json --repetitions 5 --warmup 1` | Passed; **40 TinyASR + 40 eSpeak measured trials, 0 errors** |
| Real release English file demo | Passed; 1/1 segment, real normalized transcript, one real eSpeak response, 0 errors/drops/cancellations |
| Real release French file demo | Passed; 4/4 segments, four real transcripts/responses, 0 errors/drops/cancellations |
| `benchmarks/voice/fetch-assets.sh` | Passed; all model/eight clip hashes verified, and all six new clips were forcibly re-downloaded identically from their pinned row offsets |
| `benchmarks/voice/generate-inventory.sh` | Passed; three trees/SBOMs regenerated; default GPL scan empty and SBOM local-path scan empty |
| `bash -n benchmarks/voice/fetch-assets.sh benchmarks/voice/generate-inventory.sh` | Passed |
| `sha256sum --check SHA256SUMS` in `services/voice/notices` | All 25 preserved files passed, including new Windows dependency notices |
| PR #15 Windows CI dispatch | **Blocked before a run was created**: `gh workflow run rust.yml --repo heylyfe/LyfeOS --ref claude/project-thread-1b0zvk` returned `HTTP 403: Resource not accessible by integration`; this session lacks Actions dispatch permission and did not retry or use another route |
| `cargo fmt --all -- --check` | Not run: `rustfmt` component is not installed |
| `cargo clippy --version` | Not available: `cargo-clippy` component is not installed |

The real demo commands are reproducible in [services/voice/README.md](../services/voice/README.md). They launch `../voice-tinyasr/target/release/tinyasr-worker` and `../voice-espeak/target/release/espeak-ng-worker` explicitly with `--tinyasr-worker` and `--espeak-worker`. Both demos used real TinyASR/eSpeak with **mock Core and MockAudioOutput**. Generated evidence remains in ignored `target/voice-corpus`.

## Measured results

Hardware for the real JSON report: Linux x86_64 container, 4 logical cores, Intel Xeon Platinum 8581C at 2.30 GHz, 6,359,326,720 bytes total memory, rustc 1.100.1; GPU collection disabled. This is not the owner's Ryzen/Radeon Windows PC. RSS is sampled process-tree RSS, not private commit. Worker latency includes process startup/model loading.

### Real speech — five measured repetitions plus one excluded warmup per clip

Full evidence: [linux-real-speech.json](../benchmarks/voice/results/linux-real-speech.json).

| Provider | Measured / errors | Wall p50 / p95 (ms) | Quality | Mean RTF | Max sampled RSS | Sampled CPU total | Model/data bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| TinyASR explicit en/fr worker, finished decoder | 40 / 0 | 560.225154 / 767.041587 | Mean WER 0.1177579; exact match 0.375 | 0.1063088 | 153,071,616 bytes | 26,350 ms | 77,475,098 |
| eSpeak NG separate worker | 40 / 0 | 600.459674 / 650.707977 | Not evaluated | 0.1905557 | 8,577,024 bytes | 8,000 ms | 1,512,171 |

- English (four clips/four speakers): mean WER 0.0555556, exact-match rate 0.75 over 20 trials.
- French (four clips/two speakers): mean WER 0.1799603, exact-match rate 0 over 20 trials.
- English `260-123288-0018` produced `southeast` for reference `south east`; compound spacing contributes two word-level edits under the documented WER normalization.
- French hypotheses included `suis` for `fus`, `suton` for `sultan`, and substantial proper-name/word errors on clips `1406_1028_000019` (WER 0.4) and `296_1028_000028` (WER 0.25).
- These are eight small clean/read clips, not representative bilingual accuracy, noise/accent/technical-name performance, total application memory, Windows behavior or owner-hardware results. eSpeak measurements do not evaluate intelligibility or naturalness.

Per-clip latency/WER tables and transcripts are in [the benchmark protocol](../benchmarks/voice/README.md) and the machine-readable JSON.

### Real-provider file demos

| Input | Segments started/completed | Errors / dropped / cancelled | Audio samples | Transcription total | Synthesis total | Mock output handling |
|---|---:|---:|---:|---:|---:|---:|
| English FLAC | 1 / 1 | 0 / 0 / 0 | 56,080 | 432,244 µs | 489,485 µs | 21 µs |
| French Opus | 4 / 4 | 0 / 0 / 0 | 263,896 | 1,932,314 µs | 2,481,110 µs | 106 µs |

`playback_total_us` is mock output handling, not physical playback. French energy-VAD segmentation produced four segments; this is not the same measurement as full-clip benchmark WER.

### Synthetic harness self-test

Full evidence: [linux-synthetic-self-test.json](../benchmarks/voice/results/linux-synthetic-self-test.json). The recorded fixed-transcript/tone operations remain tiny mock measurements, not real speech benchmarks. The earlier `0.000294 ms` value was 294 ns expressed in milliseconds, not 0.000294 seconds.

## Files changed

- Default crate: `services/voice/Cargo.toml`, `Cargo.lock`, `README.md`, `src/audio.rs`, `src/asr/mod.rs`, `src/tts.rs`, `src/benchmark.rs`, `src/core_contract.rs`, `src/core_contract/{asr,tts,process}.rs`, `src/{process,process_tree,pipeline,speech_queue,metrics}.rs`, `src/bin/{voice-bench,voice-demo,voice-mock-worker}.rs`, `tests/process_contract.rs`, and `notices/`.
- Removed from the default crate after moving implementations: `src/asr/tinyasr.rs` and `src/tts/espeak.rs`.
- New separate GPL workers: `services/voice-tinyasr/{Cargo.toml,Cargo.lock,src/*,tests/*}` and `services/voice-espeak/{Cargo.toml,Cargo.lock,src/*,tests/*}`.
- Benchmark/assets/evidence: `benchmarks/voice/{README.md,example.config.json,real-speech.config.json,real-speech.corpus.json,fetch-assets.sh,generate-inventory.sh,summarize-synthetic-commands.sh,synthetic-commands.config.json,synthetic-commands.corpus.json}`, default/worker dependency trees and SBOMs, regenerated `results/linux-real-speech.json`, new `french-*.config.json` / `results/french-*.json` comparisons, and `results/linux-synthetic-commands{,-summary}.json`. Generated command WAVs remain ignored.
- Documentation: `JARVIS-VOICE-API-v1.md`, `JARVIS-VOICE-COMPATIBILITY-pr13.md`, `JARVIS-VOICE-DEPENDENCIES.md`, `JARVIS-VOICE-FRENCH-ACCURACY.md`, `JARVIS-VOICE-SECURITY.md`, `JARVIS-VOICE-TECHNOLOGIES.md`, `JARVIS-VOICE-WINDOWS.md`, and this report.

## Licensing and Windows status

The default crate/dependency graph contains no GPL provider code. TinyASR code/models and eSpeak NG code/data are GPL-3.0-or-later in separate workers; distributed workers or combined applications still require explicit copyleft/source/notice review. eSpeak archives lack standalone notices. Opus Decoder omits referenced licence files and carries a libopus BSD statement. Silero is MIT; real evaluation clips are CC BY 4.0; original synthetic command texts/generated audio are marked CC0-1.0 while provider engine/model obligations remain unchanged. See [the dependency inventory](JARVIS-VOICE-DEPENDENCIES.md) and [preserved notices](../services/voice/notices/README.md). No distribution approval is claimed.

Windows evidence is **MSVC compile-check only** until the native CI/run checklist is actually executed. No Windows link/run/test, WASAPI microphone/playback, AMD GPU or owner-hardware verification was performed locally. Linux CPAL remains build-blocked by missing ALSA/pkg-config metadata. A copy-paste, explicitly **UNRUN** owner checklist with exact build/test/device commands and expected output is in [the Windows assessment](JARVIS-VOICE-WINDOWS.md).

## Known limitations

- No direct Core build/acceptance, authenticated IPC, physical stop, duplicate-final tracker or real Core retention audit.
- Canonical cancellation is limited by `&mut self` and provider cooperation. Scripted bounded barge-in and acknowledgement metrics are implemented; physical playback/acoustic stop and confirmation cancellation remain open. Linux process-tree cleanup passed; Windows Job Object runtime behavior is unverified.
- Incremental canonical TTS exists, but natural TTS, physical first-audio latency, intelligibility and listening quality were not evaluated; the recorded real benchmark uses one-shot complete calls.
- No real wake model, FAR/FRR, idle-CPU or physical microphone test.
- Eight-clip real ASR evidence is not representative; French errors are substantial on some clips. GPU metrics were not collected.
- The 40-command synthetic eSpeak→TinyASR round trip produced 39 empty-final errors and no exact matches. It is not independent accuracy evidence and does not demonstrate a reliable synthetic-command pipeline.
- Whole-file audio decode has no duration cap; Opus is curated mono/stereo family-0 at 16 kHz with pre-skip but no final granule/multistream handling.
- No native Windows runtime or physical audio verification; Linux CPAL build is blocked. PR #15 Actions dispatch was refused with HTTP 403, so no Windows CI result exists.
- GPL/missing notice/model attribution issues block distribution; SBOMs are not binary-specific or vulnerability/licence audits.
- `rustfmt` and Clippy were unavailable; formatting and Clippy cleanliness are unverified locally.

## Next actions

1. Run the PR #15 Windows CI job and the owner's native checklist; fix actual Windows build/test/device failures without enabling GPU, Python, hardware, or model downloads in CI.
2. Leave Core crate wiring to the separate integration thread; this branch supplies the canonical contract and process evidence without modifying Core.
3. Expand the licensed English/French corpus across more speakers, noise, accents and technical commands; compare a licensed pinned alternate French model/codec rather than further beam tuning, and benchmark a real wake model with FAR/FRR.
4. Evaluate natural streaming TTS alternatives against eSpeak using licensed voices and true first-audio/cancellation/physical-playback measurements.
5. Resolve GPL/source obligations and missing upstream/asset notices; produce binary-specific SBOMs before distribution.
6. Add authenticated per-user IPC, a physical stop and resource-pressure model unloading; run the scripted barge-in scenarios on physical WASAPI devices and verify the implemented process-tree cleanup in native Windows tests.

Issue `#12` and production readiness are not claimed as completed by this voice milestone.
