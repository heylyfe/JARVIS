# JARVIS voice ↔ Core API — canonical contract 1

Status: proposed canonical interface, re-assessed 2026-12-20 against [Core PR #13](https://github.com/heylyfe/LyfeOS/pull/13) at current head `e6c954c675d8f547aa5bcb0ab98337b929d7b5b6`.

**Canonical ID: `JARVIS-VOICE-CONTRACT 1`.** PR #13's executable Rust types are authoritative where its prose differs. The voice-side mirror and adapters are in `services/voice/src/core_contract.rs` and `core_contract/{asr,tts,process}.rs`.

This is not a claim that Core has accepted the contract or that the two crates have been built together. See the [complete compatibility report](JARVIS-VOICE-COMPATIBILITY-pr13.md) for every difference and remaining blocker.

## 1. Ownership and transport

- Voice owns microphone capture, wake word/VAD, ASR, TTS, audio conversion and playback.
- Core owns text interpretation, policy, approvals, tool execution, response text and verification.
- Voice input never grants permission to execute an action.
- The canonical boundary is available as in-process Rust traits and as versioned JSONL stdio between the default GPL-free crate and explicit provider workers. Every wire request/response carries `protocol: "JARVIS-VOICE-CONTRACT 1"` and a request ID; frames are capped at 16 MiB.
- Provider stdio is not authenticated general Core IPC. A later Core process boundary requires authenticated per-user IPC and must reject remote callers.
- Core must not retain raw audio or screenshots. Voice file input, explicit WAV output and benchmark assets are separate from Core retention.

## 2. Language rules

Canonical `Language` JSON values are exactly:

```text
unknown | en | fr
```

`auto` is **not** a canonical `Language` value. PR #13's prose mentions `auto`, but its executable `Language` enum does not.

The legacy provider API may accept local `auto`. Before producing a canonical final transcript:

1. Use provider-detected `en`/`fr` when available.
2. Otherwise use an explicitly configured `en`/`fr`.
3. Otherwise emit `unknown` and a visible language error on final validation. Never send literal `auto` to Core and never silently translate.

TTS requires `en` or `fr`; `unknown` is rejected. Nullable confidence means “not supplied”; no confidence value may be invented.

## 3. Speech-to-text structures

```rust
pub struct VoiceSession {
    pub session_id: u64,
    pub requested_language: Option<Language>,
    pub streaming: bool,
    pub wake_word_enabled: bool,
    pub push_to_talk: bool,
}

pub struct AudioFrame<'a> {
    pub session_id: u64,
    pub sequence: u64,
    pub timestamp_ms: u64,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub samples: &'a [i16],
}

pub struct TranscriptionResult {
    pub session_id: u64,
    pub segment_id: u64,
    pub text: String,
    pub language: Language,
    pub language_confidence: Option<f32>,
    pub is_final: bool,
    pub start_ms: u64,
    pub end_ms: u64,
}

pub enum TranscriptionEvent {
    Partial(TranscriptionResult),
    Final(TranscriptionResult),
    Cancelled { session_id: u64, segment_id: u64 },
    Error {
        session_id: u64,
        segment_id: Option<u64>,
        category: String,
        message: String,
    },
}
```

The integrating session owner defines the timestamp origin. `start_ms <= end_ms` is required. Overall recognition confidence, word timings, provider name and detected-language metadata from the legacy provider schema do not cross this canonical boundary.

### Trait

```rust
pub trait SpeechToText: Send {
    fn start_session(&mut self, session: VoiceSession, cancel: &CancellationToken)
        -> VoiceResult<()>;
    fn push_audio(&mut self, frame: AudioFrame<'_>, cancel: &CancellationToken)
        -> VoiceResult<Vec<TranscriptionEvent>>;
    fn finish_session(&mut self, session_id: u64, cancel: &CancellationToken)
        -> VoiceResult<Vec<TranscriptionEvent>>;
    fn cancel_session(&mut self, session_id: u64) -> VoiceResult<()>;
}
```

A direct Core integration must map Core's `CancelToken`, `CoreError` and `Result` to the voice implementation's types explicitly.

### Validation and ordering

Canonical frame validation rejects:

- session ID, sample rate or channel count equal to zero;
- empty samples or more than 1,000,000 samples;
- a sample count not divisible by the channel count.

The initial output of the voice conversion stage is mono, 16 kHz, signed 16-bit PCM. `ContractSpeechToText` also accepts other valid input rates/channel counts and performs resampling/downmixing before its 16 kHz VAD.

Sequence numbers must be **strictly increasing** within a session. Unknown sessions, duplicate sequences and regressions are errors. `AudioFrame.timestamp_ms` is mirrored but currently unused by the voice adapter; transcript bounds come from the VAD sample timeline, and clock/timestamp mapping remains integration work. Each segment may produce at most one accepted final. Final delivery must be serialized per session so a second final is not sent until the previous Core callback returns.

A final transcript is accepted for Core routing only when:

- `is_final` is true;
- session and segment IDs are nonzero and belong to the active session;
- trimmed text is nonempty;
- language is `en` or `fr`;
- language confidence, when present, is finite and in `0.0..=1.0`;
- timestamps are ordered;
- the `(session_id, segment_id)` final has not already been accepted.

Partial results are callbacks only and never reach the command router. ASR failure or an empty final must not become an empty user command.

### Voice adapter status

`ContractSpeechToText` implements session start/push/finish/cancel, bounded i16 frame validation, strict sequence checks, i16→f32 conversion, 16 kHz conversion, mono downmixing, VAD segmentation, partial/final/cancel/error events, and final metadata validation.

`wake_word_enabled` and `push_to_talk` are mirrored session fields, but capture-gate orchestration is not implemented by this standalone adapter. Duplicate-final tracking across delivered Core callbacks and direct Core crate integration remain open.

## 4. Text-to-speech structures

```rust
pub struct SpeechRequest {
    pub utterance_id: u64,
    pub session_id: u64,
    pub text: String,
    pub language: Language,
    pub voice_id: Option<String>,
    pub interruptible: bool,
}

pub enum SpeechEvent {
    Started { utterance_id: u64 },
    AudioChunk {
        utterance_id: u64,
        sequence: u64,
        sample_rate_hz: u32,
        channels: u16,
        pcm_i16: Vec<i16>,
    },
    Finished { utterance_id: u64 },
    Cancelled { utterance_id: u64 },
}

pub trait TextToSpeech: Send {
    fn speak(
        &mut self,
        request: SpeechRequest,
        cancel: &CancellationToken,
        sink: &mut dyn FnMut(SpeechEvent),
    ) -> VoiceResult<()>;
    fn cancel_speech(&mut self, utterance_id: u64) -> VoiceResult<()>;
}
```

Requirements:

- Utterance and session IDs are nonzero; trimmed text is nonempty. Utterance IDs must be unique within the session, including completed utterances. The adapter rejects duplicate active IDs only, so Core must track completed IDs.
- Audio chunks are ordered from sequence zero and use mono, 16 kHz, signed 16-bit PCM.
- Voice converts provider sample rates/channel layouts; Core supplies text, never audio device access.
- `interruptible` declares whether the utterance may be interrupted; it is not the legacy queue's `interrupt_previous` command.
- `SpeechEvent` has no `Error` variant. Synthesis/conversion failures return `Err`; UI error presentation must be defined by the integration.

### Voice adapter status and streaming

`ContractTextToSpeech` validates requests, maps voice/language, emits `Started`, converts provider audio to mono 16 kHz, emits ordered i16 chunks, and emits `Finished` or `Cancelled`. It supports per-utterance child tokens and `cancel_interruptible`.

`TtsProvider::synthesize_streaming` now accepts an incremental PCM callback. `ChunkConverter` performs streaming conversion/resampling and emits each chunk as it arrives; providers that only implement complete synthesis use a one-chunk compatibility fallback. The eSpeak worker implements incremental synthesis and flushes every canonical JSONL audio chunk. A delayed-worker regression proves that first audio is forwarded before a later chunk rather than buffered until completion. This establishes incremental provider/process delivery, not natural-sounding TTS or measured physical playback latency.

Because the mirrored traits use `&mut self`, concurrent `cancel_speech`/`cancel_session` calls cannot currently be made while the same adapter is mutably borrowed. In-flight process cancellation relies on the external cancellation token and kills the worker's process tree. The voice pipeline now has scripted bounded barge-in, but Core-integrated concurrent barge-in, pending-confirmation cancellation and physical playback stop remain integration work; native Windows process-tree behavior also needs runtime verification.

### Worker transport

`ProcessSpeechToText` and `ProcessTextToSpeech` implement the canonical traits over one JSON object per newline. Commands are `start_session`, `audio_frame`, `finish_session`, `cancel_session`, `speak`, and `cancel_speech`; responses are `transcription`, `speech`, `complete`, or `error`. Streaming events are forwarded immediately and `complete` terminates the request. Unknown protocols/request IDs, malformed JSON, oversized frames, disconnected workers, and callback failures are visible errors.

Each connection serializes requests. Request deadlines, external cancellation, and connection drop terminate the worker's process tree: a dedicated process group on Unix and a kill-on-close Job Object on Windows. Worker `busy`, deadline `timeout`, and active/external `cancelled` categories have cross-process regressions, including descendant-tree tests. Standard error is disabled for canonical workers so diagnostics cannot corrupt the protocol. The transport does not authenticate arbitrary Core callers or sandbox a malicious worker; Windows Job Object runtime behavior remains unverified.

## 5. Errors and cancellation

Canonical voice error categories are exactly:

```text
audio | asr | language | cancelled | timeout | tts | busy | internal
```

Current voice mapping:

| Voice error | Canonical category |
|---|---|
| `AudioInput`, `Io`, `Wav` | `audio` |
| `Asr`, `Model` | `asr` |
| `Language` | `language` |
| `Cancelled` | `cancelled` |
| `Timeout` | `timeout` |
| `AudioOutput`, `Tts` | `tts` |
| `QueueFull` | `busy` |
| `InvalidConfig`, `WakeWord`, `Core`, `Disconnected` | `internal` |

`ContractError` and `ErrorCategory` preserve these categories through serde and the worker protocol. Cross-process tests cover `busy`, `timeout`, and active/external `cancelled`; this mapping is otherwise context-free and needs direct-Core integration tests for edge cases. Core's own `CoreError::category()` values are a different layer and require deliberate mapping; they must not be silently rewritten as provider failures.

Cancellation is cooperative for in-process providers. `CancellationToken::from_check` explicitly adapts a Core-style external token check. `cancel_session` invalidates subsequent work for that session, and `cancel_speech` signals the matching utterance; process requests also kill the worker's process tree on external cancellation, deadline, or connection drop. Already returned events cannot be retracted, and cancellation never rolls back an already committed external side effect. Core must report actual execution and verification state.

A global physical stop control and authenticated Core IPC are not implemented.

## 6. Backpressure and threading

- Canonical calls and callbacks are synchronous and ordered. The integration owns worker threads and UI marshalling.
- Audio, Core-event and speech queues must be bounded. Slow Core/callback consumers must apply backpressure rather than grow queues without limit.
- The legacy pipeline's bounded segment and speech submission now blocks instead of dropping work when full.
- Real-time CPAL capture uses a bounded try-send queue and reports overflow; it must not block the OS audio callback indefinitely.
- Final Core delivery must be serialized per session. Actual Core callback behavior has not yet been integration-tested.

## 7. Legacy UI/provider schema

`services/voice/src/contract.rs` retains `VOICE_CONTRACT_VERSION = 1.0.0` for legacy diagnostics. Its direction/type envelopes include listening, push-to-talk press/release, wake-word, segment-start, partial/final transcription, synthesis/playback, cancellation and error events.

These envelopes are **not** canonical Core messages. The legacy pipeline sends partials and UI-only wake/push-to-talk/segment-start events only to diagnostics, not to its Core adapter. Legacy `request_id`/`segment_id`/`voice`/`interrupt_previous` TTS fields likewise do not replace canonical `utterance_id`/`session_id`/`voice_id`/`interruptible`.

## 8. Integration and verification gate

Before calling integration complete:

1. Build against Core and map cancellation/errors explicitly.
2. Define session ownership, timestamp origin, duplicate-final tracking and per-session callback serialization.
3. Test English/French partial and final transcripts, accents and technical names.
4. Test unsupported language, empty finals, sequence gaps/duplicates and duplicate finals.
5. Test cancellation before/during ASR, Core execution and TTS; test barge-in and confirmation behavior.
6. Test ASR/TTS errors, timeout/busy mapping, callback backpressure and actual playback stop.
7. Prove Core retains no raw audio; add authenticated IPC and a physical stop before deployment.
8. Run physical Windows microphone/playback tests and owner-hardware resource/latency measurements.

Real isolated TinyASR/eSpeak worker demonstrations, incremental canonical TTS tests, and limited Linux measurements over eight clips exist, but they do not satisfy the direct-Core, wake-word, physical-device, Windows-runtime or representative-accuracy gates.

## 9. Versioning

Breaking canonical field, type, event or semantic changes require a new explicit contract ID/version and negotiation. Additive changes must have documented default handling. The legacy UI `1.0.0` version does not version this Core contract.
