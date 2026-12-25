# Voice security, privacy, and reliability limitations

## Current safeguards

- Local pipeline with separate TinyASR/eSpeak worker processes; no cloud fallback, telemetry, account, or paid API in the real provider path. The default crate contains no GPL provider code.
- No raw audio in canonical transcription/TTS events and no recording retention by default. WAV/output files and benchmark assets exist only at explicit paths under ignored `target/` or a user-selected location. Canonical audio frames/chunks necessarily carry PCM across the provider boundary.
- Native-process temporary directories use unique creation and are removed on drop. Unix permissions are restricted to `0700`.
- The eSpeak worker installs its compile-time English/French data into the same temporary-directory mechanism; provider drop removes it. No runtime model download is performed.
- Native programs are started directly with argument arrays, never through an implicit shell. Argument placeholders do not evaluate shell syntax.
- Canonical and legacy workers use dedicated Unix process groups or Windows kill-on-close Job Objects so cancellation, timeout, normal exit, and connection drop include descendants.
- Legacy child stdout/stderr retention is capped at approximately 1 MiB per stream while continuing to drain the pipes. Canonical JSONL stdio instead caps each frame at 16 MiB, validates protocol/request IDs, disables worker stderr in the client, and cleans up the worker process tree on partial initialization, request failure, or shutdown.
- Segment and speech queues are bounded and now block submitters to apply backpressure instead of silently dropping work. Real-time CPAL capture retains a separate bounded try-send queue and stops with an error on overflow.
- Speech interruption uses generation invalidation as well as cancellation tokens, preventing stale queued utterances from starting.
- Explicit asset fetching pins model revisions and verifies compressed/decompressed model and clip SHA-256 hashes. Existing assets can be reverified offline. Temporary signed clip URLs are not committed or printed.
- Mock Core exposes no tools. Real action authorization remains outside the voice subsystem.

## Limitations and required follow-up

- Text passed through `{text}` in a one-shot process argument can be visible in the host process list to other local users. The canonical persistent worker accepts `speak` requests over stdin instead; use that interface for sensitive transcripts after authenticating the general Core boundary.
- Temporary-file confidentiality on Windows depends on the user profile ACL; it has not been tested.
- Native executables, libraries and models are trusted inputs. Their provenance, sandboxing, network behavior and licences require separate audit. Process adapters and the TinyASR/eSpeak workers are not security sandboxes; a malicious model/native dependency runs with the invoking user's privileges. Separate processes limit linking, not privileges or all GPL obligations.
- Hash pins detect changes from the recorded artifacts but do not prove that the original model, dataset, crate or dataset API was trustworthy. Initial fetches still trust the configured HTTPS sources.
- In-process cancellation is cooperative. A native library stuck inside one inference call cannot be interrupted until its next check. TinyASR checks between input chunks/decoder iterations and eSpeak checks during its synthesis callback; neither provides hard real-time preemption. Canonical process requests additionally kill the worker process tree on external cancellation/deadline and return `cancelled`/`timeout`.
- Worker cleanup uses a dedicated Unix process group or a Windows kill-on-close Job Object, followed by direct-child kill/wait as a fallback. Eleven descendant-tree regressions passed on Linux. Reader threads are detached on cancellation rather than waited on indefinitely. Windows Job Object runtime behavior, nested-job restrictions, and deterministic memory reclamation remain unverified.
- Canonical STT/TTS traits mirror Core's `&mut self` shape. Concurrent `cancel_session`/`cancel_speech` cannot currently be called during a mutable borrow; in-flight cancellation relies on external tokens/provider checks or direct-worker termination. Already emitted events cannot be retracted, and canonical TTS does not own a separate Core player.
- The CPAL input callback hands audio through a bounded queue. Overflow stops capture with an error rather than silently losing speech.
- CPAL output uses a small mutex-protected playback state and allocates a callback buffer. Lock contention can produce silence, and the renderer is not verified real-time-safe. WASAPI behavior and physical playback remain untested.
- Whole-file WAV/FLAC/Opus decoding buffers the entire recording before chunking and has no file-size/duration cap. Use trusted, bounded corpus files or add streaming decode and limits before opening untrusted input.
- Opus decoding is limited to mono/stereo family-0 streams at 16 kHz. It handles pre-skip but not final granule trimming or multistream/chained logical streams; it is a curated-corpus decoder, not a general production Opus stack.
- Energy VAD can false-trigger on tones, music and noise and can split utterances, as the four-segment French demo illustrates. Neural VAD/end-of-turn evaluation is required.
- Wake-word scores are not calibrated probabilities. False accepts, false rejects, idle CPU and performance across accents/noise have not been measured with a real wake model.
- No global physical stop hotkey, visible microphone indicator, authenticated Core IPC, adaptive model unloader or gaming-mode resource manager is implemented.
- Canonical error mapping is context-free, although worker `busy`/`timeout`/`cancelled` and external-token regressions now exist. Direct Core `CancelToken`/`CoreError` mapping is absent; integration tests must verify that errors and cancellation are not misreported across that boundary.
- Benchmark RSS is sampled process-tree RSS, not private commit. Linux high-water marks include earlier harness activity and values within one process are not additive. GPU fields are null unless separately measured.
- The SBOM/dependency inventory is not a vulnerability scan, licence audit or binary-specific distribution manifest.
- No screen capture, password-field access, elevation, shell tool, anti-cheat interaction or autonomous consequential action is part of this branch.

Before integration, add authenticated per-user Core IPC, explicit microphone consent and activity UI, a physical stop path, resource-pressure/model-unloading policy, and native Windows process-tree/security tests. Provider workers now exist but are not sandboxes or authenticated general Core IPC. Resolve the GPL/notice packaging blockers in [the dependency inventory](JARVIS-VOICE-DEPENDENCIES.md) before distribution.
