# LyfeOS voice subsystem

Status: native Rust prototype, 2026-12-20. Real offline TinyASR ASR and eSpeak NG TTS run as separate worker processes on Linux file audio in English and French. Physical microphone/speaker operation, Windows runtime, real wake-word accuracy, and direct JARVIS Core integration are not verified.

## Implemented

- WAV input/output, optional pure-Rust FLAC and Ogg Opus decoding, integer/float PCM conversion, mono downmixing, streaming resampling, and bounded buffering.
- Adjustable energy VAD with arbitrary chunk sizes, pre-roll, minimum speech duration, end padding, silence segmentation, short-noise rejection, and maximum-segment splitting.
- Object-safe ASR, TTS, wake-word, audio input/output, and Core interfaces.
- Canonical `JARVIS-VOICE-CONTRACT 1` types and STT/TTS adapters mirroring Core PR #13 head `e6c954c675d8f547aa5bcb0ab98337b929d7b5b6`, plus separate legacy UI/provider diagnostics. See [the API](../../docs/JARVIS-VOICE-API-v1.md) and [compatibility report](../../docs/JARVIS-VOICE-COMPATIBILITY-pr13.md).
- GPL-free canonical JSONL stdio transport with request IDs, protocol validation, a 16 MiB frame cap, request deadlines, external cancellation mapping, and immediate event forwarding.
- Shared process-tree cleanup for canonical and legacy workers: dedicated Unix process groups and Windows kill-on-close Job Objects. Eleven descendant-tree regressions cover cancellation, timeout, connection drop, and normal exit; Linux passed and Windows is compile-checked only.
- Canonical `timeout`, `busy`, and `cancelled` error round trips with cross-process regressions.
- Incremental canonical TTS conversion/resampling and per-chunk worker flushes. Complete-only providers retain a one-chunk fallback; the legacy one-shot file demo still measures complete synthesis.
- Real offline TinyASR 0.1.0 ASR in `services/voice-tinyasr`, with streaming and finished-recording decode modes, word timings, explicit English/French model routing, cooperative cancellation, and visible empty-final/language errors. Streaming exposes `low_cpu` and `decode_rtf`; defaults are unchanged after the [French settings investigation](../../docs/JARVIS-VOICE-FRENCH-ACCURACY.md). Automatic language identification is not configured.
- Real offline eSpeak NG 0.3.0 pure-Rust TTS in `services/voice-espeak`, with compile-time English/French data, 22,050 Hz mono PCM, non-silent output tests, incremental canonical chunks, and cancellation checks. The voice is robotic/formant; no naturalness or intelligibility claim is made.
- Native-process ASR/TTS adapters with argument templates, no implicit shell, timeouts, cancellation, capped diagnostics, and temporary-file cleanup.
- Built-in template wake word (`TemplateWakeWord`): matches live audio against 1+ reference WAV clips you record (MFCC + DTW, no extra dependencies, no model download). Off unless you pass reference clips. Tested on synthetic audio only; no real-voice false-accept/reject measurement yet.
- Optional CPAL 0.18 device enumeration, stable device IDs with legacy name fallback, capture, format conversion, and playback source. Windows compile checking passes; no physical device has been tested.
- Push-to-talk-by-default, optional continuous/wake-word capture gates, bounded segment/speech queues with backpressure, structured errors, metrics, and text input. Microphone demo controls are Enter to start/end and `q` to quit; offline file demos remain continuous.
- Bounded barge-in invalidates queued work, closes the worker-start race, and waits up to 100 ms by default for active speech to acknowledge cancellation. Scripted tests cover press/release, playback interruption, and timeout. Stop count/total/max/timeouts are metrics; physical acoustic latency remains unverified.
- End-to-end file demonstration: compressed audio → VAD → real TinyASR worker → mock Core → real eSpeak worker → mock output/WAV capture.
- Reproducible ASR/TTS/wake-word benchmark harness with English/French corpus metadata, WER, exact match, latency percentiles, real-time factor, model/hardware configuration, and sampled CPU/RSS data. Explicit corpus generation verifies pinned WAV hashes; the 40-command eSpeak→TinyASR run is labelled synthetic and currently has 39 empty-final errors.

Whole-file WAV/FLAC/Opus decoding buffers the entire recording and has no duration cap. Opus is limited to curated mono/stereo family-0 streams at 16 kHz, with pre-skip handling but no final granule trimming or multistream/chained-stream support. Use trusted bounded inputs, not arbitrary untrusted streams.

## Verification matrix

| Component | Linux evidence | Windows evidence | Current limitation |
|---|---|---|---|
| Audio conversion, VAD, queues, canonical/legacy contracts | 54 default library tests + 11 process integration tests passed | Compile-checked; not run | Energy VAD is not a neural VAD; direct Core build is absent |
| Push-to-talk and bounded barge-in | Scripted start/end, active-playback stop within 250 ms test bound, metrics, and timeout regressions passed; all process-tree tests still pass | Compile-checked; not run | Enter-toggle/WASAPI/physical acoustic stop and the 100 ms demo bound are unverified on Windows |
| TinyASR English/French ASR | Real isolated-worker inference on four clips per language; 40/40 measured trials, zero errors; real file demos | `x86_64-pc-windows-msvc` compile-check only | Small clean/read corpus is not representative; no Windows inference or owner-hardware measurement |
| eSpeak NG English/French TTS | Real non-silent PCM tests, 40/40 benchmark trials, canonical streaming test, and real file-demo synthesis | Compile-check only | Robotic voice; no listening test, physical playback, or Windows runtime test |
| End-to-end file demo | Separate real ASR/TTS workers with mock Core and `MockAudioOutput`; English 1 segment, French 4, zero errors/drops | Not run | Not a physical audio or real Core demonstration |
| Canonical process transport | ASR round trip, `busy`, `timeout`, active/external `cancelled`, first-chunk, and descendant-tree regressions | Compile-check only | Linux process groups passed; Windows Job Object runtime is unverified and authenticated Core IPC is unimplemented |
| Template wake word | 9 unit tests on synthetic audio (detect once, reject other word/silence/noise, chunking, resampling, reset, cancel, WAV load) | Compile-check only | No real voice, FAR/FRR, idle-CPU, or physical microphone test |
| CPAL microphone/playback | Native Linux build remains blocked by missing ALSA development metadata | MSVC all-target compile-check passed with native audio | Compile-only; WASAPI negotiation, permissions, hotplug, capture and playback unverified |
| Benchmark timing/units | Regressions for ns→ms, delayed ASR, non-empty first partial, nearest-rank percentiles, JSON labels, RTF and model deduplication | Not run | Sampled Linux RSS is not Windows private commit; GPU not collected |
| `rustfmt` and Clippy | Components are not installed | Not tested | rustc warning checks and tests used instead |

## Build and test

Default GPL-free crate:

```bash
cd services/voice
cargo check --locked --all-targets
cargo test --locked
```

Separate GPL workers, only when explicitly approved:

```bash
cd services/voice-tinyasr
cargo test --locked
cargo build --locked --release

cd ../voice-espeak
cargo test --locked
cargo build --locked --release
```

Optional real TinyASR canonical test, run from `services/voice-tinyasr` after fetching assets (paths are relative to that crate):

```bash
cd services/voice-tinyasr
TINYASR_TEST_MODEL=../../target/voice-models/en-ru-uk.tzf \
TINYASR_TEST_VAD=../../target/voice-models/silero_vad.onnx \
TINYASR_TEST_INPUT=../../target/voice-corpus/en-6930-75918-0000.flac \
cargo test --locked --test process_contract -- --ignored
```

Windows compile-only checks used from `services/voice`:

```bash
cargo check --locked --target x86_64-pc-windows-msvc --all-targets
cargo check --locked --target x86_64-pc-windows-msvc --all-targets \
  --features native-audio,corpus-codecs
```

Run the same target check independently in each worker directory. These commands do not link a Windows application, run Windows tests, or verify WASAPI devices. `native-audio` on Linux additionally requires `pkg-config` and ALSA development metadata; no system package was installed. See the **UNRUN** [native Windows checklist](../../docs/JARVIS-VOICE-WINDOWS.md).

## Demonstrations

Mock end-to-end demo; its warnings are intentional:

```bash
cd services/voice
cargo run --locked --release --bin voice-demo -- \
  --language fr \
  --output /tmp/voice-demo.wav \
  --events /tmp/voice-events.jsonl
```

Build both real workers as above, fetch the explicit pinned assets, then run the real offline English file demo:

```bash
cd services/voice
../../benchmarks/voice/fetch-assets.sh
cargo run --locked --release --features corpus-codecs --bin voice-demo -- \
  --input ../../target/voice-corpus/en-6930-75918-0000.flac \
  --language en \
  --tinyasr-worker ../voice-tinyasr/target/release/tinyasr-worker \
  --tinyasr-model ../../target/voice-models/en-ru-uk.tzf \
  --tinyasr-fr-model ../../target/voice-models/fr-de.tzf \
  --tinyasr-vad ../../target/voice-models/silero_vad.onnx \
  --tinyasr-finished \
  --espeak-worker ../voice-espeak/target/release/espeak-ng-worker \
  --output ../../target/voice-corpus/en-e2e-response.wav \
  --events ../../target/voice-corpus/en-e2e-events.jsonl \
  --threads 2 --beam 4
```

For French, use `--input ../../target/voice-corpus/fr-1406_1028_000000.opus`, `--language fr`, and French output/event paths. The asset fetcher is an explicit network operation on first use; repeat hash verification is offline. Models and generated audio remain outside Git.

The real demo uses `MockCoreAdapter` and `MockAudioOutput`. It proves real ASR and TTS execution, not real Core actions or physical playback. Microphone mode is available only with `native-audio` and remains physically unverified. Microphone capture defaults to push-to-talk: press Enter to start, Enter again to end, and type `q` then Enter to quit. `--continuous` explicitly selects continuous capture; supplying one or more `--wake-ref FILE.wav` (your own recordings of the wake word, 0.2 to 3 s each) selects optional wake-word mode. Offline `--input` and generated demos remain continuous for deterministic scripted evaluation. The console toggle is not a global hotkey or production UI. Run `voice-demo --help` for exact CLI options. The adapters do not download executables or models.

## Benchmark

```bash
cd services/voice
cargo run --locked --release --bin voice-bench -- \
  --self-test \
  --output ../../benchmarks/voice/results/linux-synthetic-self-test.json \
  --repetitions 5 --warmup 1

# After building both workers and fetching explicit assets:
cargo run --locked --release --features corpus-codecs --bin voice-bench -- \
  --config ../../benchmarks/voice/real-speech.config.json \
  --output ../../benchmarks/voice/results/linux-real-speech.json \
  --repetitions 5 --warmup 1
```

Regenerate and evaluate the explicitly synthetic 40-command set with the real workers:

```bash
cargo run --locked --release --bin voice-bench -- \
  --config ../../benchmarks/voice/synthetic-commands.config.json
../../benchmarks/voice/summarize-synthetic-commands.sh
```

That run currently produces 39 empty-final provider errors and one non-empty hypothesis; it is not independent accuracy evidence. See the [benchmark protocol and latest measurements](../../benchmarks/voice/README.md), [canonical Core API](../../docs/JARVIS-VOICE-API-v1.md), [technology evaluation](../../docs/JARVIS-VOICE-TECHNOLOGIES.md), [dependencies and licences](../../docs/JARVIS-VOICE-DEPENDENCIES.md), [security limitations](../../docs/JARVIS-VOICE-SECURITY.md), [Windows assessment](../../docs/JARVIS-VOICE-WINDOWS.md), and [milestone report](../../docs/JARVIS-VOICE-REPORT.md).

## Licensing and privacy

The default crate and its default dependency graph contain no GPL provider code. TinyASR code/models and eSpeak NG code/data are GPL-3.0-or-later and are isolated in separately built worker executables; process separation does not remove distribution obligations. Missing upstream archive notices remain open packaging blockers. Evaluation clips are CC BY 4.0. See the [dependency inventory](../../docs/JARVIS-VOICE-DEPENDENCIES.md) before distribution.

Raw audio is processed in memory and is not retained by default. WAV output occurs only at an explicit output path. Native-process temporary directories are removed after each request. The mock Core only echoes text; it exposes no shell, file, settings, or automation action. Real Core actions remain behind Core policy.
