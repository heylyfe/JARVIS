# JARVIS Core + Voice integration (JARVIS-VOICE-CONTRACT 1)

Status: **integrated on Linux CPU, end to end, with real speech, a real LFM3 1.7B Core turn and real eSpeak NG output.** Not run on Windows, the owner PC, a microphone, a speaker or a GPU.

Integration branch built from `main` (`d763fa2`) by merging, without modifying either source branch:

| Source | Branch | Head merged |
|---|---|---|
| Core, PR #13 | `vibe/jarvis-7c32a2` | `9066d85`, then `6b6ef4e` |
| Voice, PR #14 | `vibe/jarvis-voice-ab58a0` | `3ab980e`, then `a21982a` |

The only merge conflict was `.gitignore` in the first merge (both sides added lines); both sets were kept. The refresh to `6b6ef4e`/`a21982a` merged cleanly. Results below are for the latest heads; the first run is kept for comparison.

## Shape

```text
 speech clip ──► jarvis-voice-e2e / any Core host
                   │
                   │  jarvis-voice-bridge (UNLICENSED, permissive deps only)
                   │   WorkerSpeechToText ─ implements jarvis_core::voice::SpeechToText
                   │   WorkerTextToSpeech ─ implements jarvis_core::voice::TextToSpeech
                   │   CancelToken → CancellationToken, CoreError ⇄ ContractError
                   │
   JSONL stdio     ├──► tinyasr-worker   (GPL-3.0-or-later, separate process, optional)
   JARVIS-VOICE-   │        final transcript (en/fr)
   CONTRACT 1      │
                   ├──► JarvisCore::handle_transcription  → llama-server (LFM3 1.7B, CPU)
                   │
                   └──► espeak-ng-worker (GPL-3.0-or-later, separate process, optional)
                            streamed PCM chunks → sink → WAV
```

- Core (`apps/jarvis`) stays dependency-free (`serde`, `serde_json`) and keeps its own trait definitions. The only Core change is a new `CoreError::Busy(String)` (category `busy`).
- The voice crate (`services/voice`, default features) supplies the canonical wire transport (`ProcessSpeechToText`, `ProcessTextToSpeech`). It is unchanged.
- The new crate `apps/jarvis-voice-bridge` depends on both. Its normal dependency tree (with `corpus-codecs`) has 35 packages and no TinyASR/eSpeak/GPL crate; see `benchmarks/jarvis-voice-e2e/dependency-tree.txt`. The workers are found only by executable path at runtime, so a build without them still compiles and runs; a missing worker fails visibly with the canonical `internal` category.

## Error and cancellation mapping

| Canonical category | Core error | Round trip |
|---|---|---|
| `cancelled` | `CoreError::Cancelled` | exact both ways |
| `timeout` | `CoreError::Timeout(msg)` | exact both ways (message kept) |
| `busy` | `CoreError::Busy(msg)` (new) | exact both ways (message kept) |
| `language` | `CoreError::LanguageRequired` | category kept; voice message replaced by Core's |
| `audio`, `asr`, `tts`, `internal` | `CoreError::Internal("voice <category>: msg")` | one way; stage stays visible in the message |

Every other Core error is reported to voice as `internal`.

`voice_cancellation(&CancelToken)` returns a live view (`CancellationToken::from_check`) rather than a copy. The voice transport polls it every 20 ms while waiting on a worker and kills the worker on cancellation; Core polls the same token around model and tool work. One token therefore governs ASR, the Core turn and TTS.

## Decisions taken (defaults)

Marie asked for decisions to be made rather than asked. These are the defaults this branch uses, each reversible:

1. **Separate bridge crate, not a Core feature.** A `voice-workers` feature in Core would have pulled `serde_json` down from 1.0.157 to the voice crate's pinned 1.0.149 in Core's lock file and changed the crate PR #15 CI builds. A bridge crate leaves Core's lock file and default build untouched.
2. **Add `CoreError::Busy`** instead of mapping `busy` to `ResourceExceeded` or `Internal`, so `busy` is distinguishable and round-trips.
3. **Join all VAD segments of one push-to-talk session into one Core command.** The TinyASR worker's VAD often splits one utterance into several finals. Routing only the first dropped most of each French sentence in the first run (for example only "Pendant le second siècle"). Running one Core turn per segment would answer half-sentences. Finals are joined in segment order; mixed-language segments become `unknown`, which Core refuses; duplicate finals, ASR `error` and `cancelled` events fail the turn.
4. **Hide model-visible tools in the end-to-end run**, as Core's `real_inference` test does. Real tool-selection accuracy is still unverified (see `VERIFICATION.md`), and this run measures the voice and model path. `--allow-tools` turns them back on.
5. **Explicit language per clip.** TinyASR has no language identification. Without a hint, the transcript is `unknown` and Core refuses it, which is the contract's rule; this is tested below rather than worked around.
6. **TTS language follows Core's turn language**, falling back to the transcript language when Core reports `unknown`.
7. **Branch name** `claude/project-thread-mfo6so` (this session's required branch) instead of `integration/jarvis-core-voice`.

## Tests

Linux, `rustc 1.97.0`:

| Command | Result |
|---|---|
| `cd apps/jarvis-voice-bridge && cargo test --locked` | 8 unit + 5 cross-process tests passed |
| `cd apps/jarvis-voice-bridge && cargo clippy --all-targets --features corpus-codecs -- -D warnings` | clean |
| `cd apps/jarvis-voice-bridge && cargo fmt --check` | clean |
| `cd apps/jarvis && cargo test --locked` | 104 passed, 2 ignored (real-model tests, as on PR #13) |
| `cd apps/jarvis && cargo clippy --all-targets --locked -- -D warnings` | clean |
| `cd services/voice && cargo test --locked` | 62 passed |
| `cargo check --all-targets --target x86_64-pc-windows-msvc` for Core, bridge (default and `corpus-codecs`) | passed; **compile-check only** |

Cross-process tests (`tests/worker_bridge.rs`) use a GPL-free test worker (`jarvis-voice-test-worker`, a copy of the voice mock worker) and Core's scripted model:

- full spoken turn: worker ASR → Core `handle_transcription` → worker TTS with streamed chunks;
- same session started twice → `CoreError::Busy`, category `busy`, round-trips;
- 200 ms worker deadline against a 1 s worker → `CoreError::Timeout` in under 900 ms, round-trips;
- Core token cancelled after the first TTS chunk → `CoreError::Cancelled`, the second chunk (due 400 ms later) never arrives, worker killed;
- pre-cancelled Core token → `Cancelled` before any worker starts.

## Real end-to-end run (Linux CPU)

Environment: Linux x86_64 container, Intel Xeon @ 2.30 GHz, 4 vCPU, 15 GiB RAM. **Not owner hardware, not Windows, no GPU.**

Reproduce (downloads nothing; assets are hash-checked):

```bash
bash benchmarks/voice/fetch-assets.sh          # TinyASR models, Silero VAD, 8 CC BY 4.0 clips
# llama.cpp b13541 + LFM3 GGUF into target/real-inference/ per docs/jarvis/VERIFICATION.md,
# then: (cd target/real-inference && sha256sum -c SHA256SUMS)
(cd services/voice-tinyasr && cargo build --release --locked)
(cd services/voice-espeak  && cargo build --release --locked)
(cd apps/jarvis-voice-bridge && cargo build --release --locked --features corpus-codecs --bins)
bash benchmarks/jarvis-voice-e2e/run-e2e.sh
```

### Assets (all `sha256sum -c` OK)

| Asset | Bytes | SHA-256 |
|---|---:|---|
| `llama-b13541-bin-ubuntu-x64.tar.gz` | 24,803,490 | `3d9c0971ffab1db10721a27af6aa734d313313ef4e4721e6660443d4ef2767f0` |
| `llama-b13541/llama-server` | 30,840 | `e0a53e1c84591667964b0d143add04868328605da964d7a59e17e6e9288ede32` |
| `LFM3-1.7B-Q4_K_M.gguf` (`LiquidAI/LFM3-1.7B-GGUF@cd0c74c5`) | 1,099,627,808 | `3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4` |
| LFM3 `LICENSE` | 10,574 | `4d28ca14dedc0b3d0fcc2b3339f0e79931faa33874f3d24f522183a8fc70068c` |
| LFM3 `README.md` | 6,989 | `71b4dfe7b015b1bd0df6bf3e637966a670ff41e150f0683bca959d5c8203635e` |
| TinyASR models, Silero VAD, 8 clips | see `benchmarks/voice/fetch-assets.sh` | all verified by the script |

Locally built binaries for this run (rustc 1.97.0, release; not reproducible-build hashes, recorded for traceability only):

| Binary | SHA-256 |
|---|---|
| `jarvis-voice-e2e` | `274c3467d1638fbd0d9e2c14d1d8ceb34e05729b90367b26612e6b7fa07c3ec1` |
| `tinyasr-worker` | `cd06d65f0b0b37642b46a6a38fbe59aa1909d227caafb3921e1d4d2d3fd66ff4` |
| `espeak-ng-worker` | `99fb7a5432a16cac44f528fc076dd262627f42d760aed90fd583986ac4560e68` |

Settings: llama-server CPU `--device none`, 0 GPU layers, 4 threads, 1,024 context, loopback with bearer key; TinyASR `finished_recording` decoder with explicit en/fr routing; eSpeak NG bundled en/fr data; 10 ms (160-sample) frames; tools hidden. Each run is a cold start: llama-server loads the GGUF inside the Core turn.

### Results (Core `6b6ef4e`, Voice `a21982a`): 8 of 8 real clips completed a spoken turn

Full JSON: `benchmarks/jarvis-voice-e2e/results/linux-cpu-e2e.json`. First run (Core `9066d85`, Voice `3ab980e`): `linux-cpu-e2e-core9066d85-voice3ab980e.json`.

ASR transcripts were byte-identical in both runs:

| Clip | ASR transcript (sent to Core) | Core reply (latest run) | Reply speech |
|---|---|---|---:|
| en 1580-141083-0051 | Only for a minute or so... | I'm here. Just waiting. | 1.8 s |
| en 260-123288-0018 | The raft bears on still to the southeast. | No action needed. | 1.2 s |
| en 6930-75918-0000 | Concord returned to its place amidst the tents. | I have no actionable intent here. … | 9.5 s |
| en 8455-210777-0029 | Thinking of all this, I went to sleep. | Sleep well! | 0.9 s |
| fr 1406_1028_000000 | Pendant le second siècle Je fis serment … près de lui en esprit. | **English:** I am JARVIS and I do not have a memory … | 6.6 s |
| fr 1406_1028_000019 | Charia Rico Senti. Isheir Hazad, reprenant son discours … | **English:** I don't have information about Charia Rico Senti … | 6.3 s |
| fr 296_1028_000005 | Si le sulton voulait me laisser vivre encore aujourd'hui … | Je ne comprends pas cette phrase. … | 4.3 s |
| fr 296_1028_000028 | Dinarzade ne fout pas paraiseuse à réveiller la sultane … | Je suis désolée, je ne comprends pas ce texte en français. … | 5.5 s |

Every route was `Model`, every reply finished with non-silent 16 kHz PCM, and Core unloaded the model at shutdown each time.

| Stage (8 turns) | First run min / median / max | Latest run min / median / max |
|---|---:|---:|
| ASR: worker start + push + finish | 472 / 683 / 999 ms | 532 / 783 / 2,772 ms |
| Core turn, including cold LFM3 load | 4,099 / 5,876 / 9,476 ms | 2,763 / 4,405 / 6,280 ms |
| TTS first audio chunk | 17.5 / 24.5 / 40.0 ms | 14.6 / 21.6 / 48.7 ms |
| TTS complete | 21 / 43 / 64 ms | 16 / 27 / 57 ms |
| End to end (clip in → last PCM out) | 4,716 / 6,646 / 10,539 ms | 3,317 / 5,812 / 7,405 ms |
| Peak sampled RSS, model + workers | 2.34–2.37 GB (7 turns) | 2.34–2.37 GB (8 turns) |

The 2,772 ms ASR maximum is one English clip whose worker start took 2,679 ms (the first worker launch after the rebuild); the other seven took 532–1,068 ms for the whole ASR stage. It is a single cold-start outlier, not a transcript change.

### What changed with Core `6b6ef4e`

Core's stricter intent prompt changed behaviour on these non-command clips:

- **All 8 turns are now `NoAction`** (first run: 7 `Completed`, 1 `NoAction`). The model now picks `noop` for statements, so replies are short and the turns are faster (median Core turn 5.9 s → 4.4 s).
- **2 of 4 French clips were answered in English**, and eSpeak then read that English text with the French voice, because Core reported the turn language as `fr`. In the first run one French reply drifted into English partway through. The new prompt no longer asks for a reply in the user's language; Core still sends `Language: fr` with the input, but LFM3 ignored it. This is a Core prompt or model issue, not a bridge issue; the bridge speaks Core's text in Core's turn language as designed. Suggested Core fix: say explicitly in the system prompt that `text` must be in the input's language, and add a real-model check for it.

### Negative and cancellation cases

- **No language hint:** the same English clip without `--language` produced an `unknown` transcript; Core refused it with `language_required` and nothing reached the model or TTS (exit 1).
- **Cancel during the real model turn:** cancelling the Core token 1.5 s into a French turn (after ASR, inside LFM3 load/generation) returned `cancelled` after 1,553 ms (first run) and 1,569 ms (latest run), with no loaded or cleanup-pending model, and `pgrep -x llama-server` found no process 0.5 s later.

### What the results do not show

- **Answer quality.** The clips are audiobook sentences, not commands. In the first run LFM3 mostly paraphrased or commented, and one reply invented historical facts; in the latest run it mostly declined (`noop`). Reply language is unreliable for French (see above).
- **ASR accuracy.** French proper names are badly misrecognised ("Charia Rico Senti" for "Schahriar y consentit"), consistent with PR #14's French WER of about 0.18. The corpus is small and not representative.
- **TTS intelligibility.** A rough back-check transcribed each reply WAV with the same TinyASR worker (streaming decoder; the finished-recording decoder returns empty text for eSpeak's formant voice). It returned text for 3 of 8 and an empty-transcript error for 5 of 8, in both runs. That says more about TinyASR on synthetic speech than about eSpeak, and is not a quality metric.
- **Steady-state latency.** Every turn cold-starts llama-server and both workers. A resident model would remove about 1.1 s; this was not measured here.
- **Peak memory accuracy.** RSS comes from a 50 ms `ps` sampler that can double-count shared pages and miss short peaks. In the first run the eSpeak worker's name was truncated by `ps`, so its about 8 MB was not counted, and one clip's sample was overwritten by the no-language run; both are fixed in the latest run.

## Not done, and blocked

- **Windows:** no Windows build, test, runtime, WASAPI microphone, speaker, GPU or owner-hardware result. MSVC results above are `cargo check` only.
- **CI:** this branch adds no workflow. PR #15's Windows workflow builds only the crates it lists; the bridge is not among them. No workflow was dispatched from this session.
- **Live audio:** microphone capture, VAD-driven push-to-talk, speaker playback, barge-in during real playback and the physical stop control are not wired to Core yet.
- **Process boundary security:** the contract says a later process boundary must use authenticated per-user IPC. The worker transport is a parent-owned stdio pipe to a child the host launched, which is not reachable by other users, but it is not the authenticated Core IPC the contract describes.
- **Distribution:** TinyASR and eSpeak NG workers are GPL-3.0-or-later; LFM3 is under the `lfm1.0` licence with notice and revenue-threshold terms. Neither is redistributable from this branch without the review PR #13 and PR #14 already list.
- **Naming:** `AGENTS.md` asks for functional names with no `Lyfe` prefix. The voice crate from PR #14 is named `lyfe-voice`; this branch does not rename it, to keep PR #14 mergeable as is.
