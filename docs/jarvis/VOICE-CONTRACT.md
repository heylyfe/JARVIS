# Proposed voice integration contract — JARVIS-VOICE-CONTRACT 1

Status: Core reference aligned with the draft PR #14 voice adapter. The Rust traits in `apps/jarvis/src/voice.rs` are the executable Core reference; this document is the coordination contract. Voice implementation status and hardware verification remain owned by the voice agent.

Integration: `apps/jarvis-voice-bridge` implements these traits over the voice crate's stdio worker transport and maps the `busy` category to `CoreError::Busy`. See [VOICE-INTEGRATION.md](VOICE-INTEGRATION.md).

## Ownership and transport

The voice subsystem owns microphone capture, wake word/VAD, ASR and TTS implementation selection. JARVIS Core owns text interpretation, policy, tool execution and response text. Communication is in-process through Rust traits initially; a later process boundary must use authenticated per-user IPC and reject remote callers. No audio or screenshots are persisted by Core.

## Input and transcription

```text
VoiceSession {
  session_id: u64,
  requested_language: Optional<Language>,  // unknown, en, or fr; never auto
  streaming: bool,
  wake_word_enabled: bool,
  push_to_talk: bool
}

AudioFrame {
  session_id: u64,
  sequence: u64,
  timestamp_ms: u64,
  sample_rate_hz: u32,
  channels: u16,                 // initially mono, 16 kHz, signed 16-bit PCM
  samples: borrowed [i16]
}

TranscriptionResult {
  session_id: u64,
  segment_id: u64,
  text: String,
  language: Language,            // en, fr, unknown
  language_confidence: Option<f32>, // 0.0..=1.0 when supplied
  is_final: bool,
  start_ms: u64,
  end_ms: u64
}
```

`SpeechToText::push_audio` accepts one frame and returns zero or more transcription events. `finish_session` flushes a final result or returns an error. Partial results are callbacks only and never reach the command router. The voice agent must reject mismatched session/segment IDs and duplicate finals before invoking Core. Core accepts a transcript only when `is_final` is true, text is non-empty, language is English or French, confidence is valid when supplied, and timestamps are ordered. Unsupported or uncertain language produces a visible language error; it is not silently translated.

Core `Language` JSON accepts only `unknown`, `en` and `fr`; `auto` is rejected. Voice-internal automatic language selection maps to Core `unknown` (or an absent requested-language hint), never to a Core `auto` value. Only a final transcript with a resolved, detected or explicitly confirmed provider language of `en`/`fr` may trigger actions. Automatic selection without a detected language remains `unknown` and is rejected before routing, tool execution or conversation-context changes.

When Core has one pending action, a final transcript containing exactly `yes`/`no` or French `oui`/`non` approves or denies it. Partial transcripts are still rejected, and any other final text returns `ConfirmationPending` without executing the action or changing files, settings or network state.

## Streaming, ordering and backpressure

Audio sequence numbers must increase monotonically within a session. ASR may emit partial transcripts, but only one final transcript is accepted per segment. The voice agent must apply backpressure when Core or the callback queue is busy; unbounded audio and event queues are forbidden. Core processing is synchronous in the prototype, so the voice agent must not send a second final segment for the same session until the prior callback returns.

## Cancellation and interruption

Every audio push, finalisation, Core turn and TTS call receives a cooperative `CancelToken`. `cancel_session(session_id)` invalidates all partial and final events for that session. A new push-to-talk session or barge-in cancels the old ASR session, pending confirmation and interruptible TTS before starting new work. Cancellation never rolls back an already committed external side effect; Core reports the actual execution and verification state instead.

## Errors

Errors carry `session_id`, `segment_id` when applicable, a stable category and a human-readable message. Categories are `audio`, `asr`, `language`, `cancelled`, `timeout`, `tts`, `busy` and `internal`. ASR failure must not be converted into an empty user command. TTS failure must not change a tool result into success or failure. Core errors remain visible to the voice UI.

## TTS output

```text
SpeechRequest {
  utterance_id: u64,
  session_id: u64,
  text: String,
  language: Language,
  voice_id: Optional<String>,
  interruptible: bool
}

SpeechEvent::Started { utterance_id }
SpeechEvent::AudioChunk { utterance_id, sequence, sample_rate_hz, channels, pcm_i16 }
SpeechEvent::Finished { utterance_id }
SpeechEvent::Cancelled { utterance_id }
```

`TextToSpeech::speak` streams signed 16-bit PCM through callbacks and honours cancellation between chunks. `cancel_speech(utterance_id)` stops playback and pending synthesis. The initial output format is mono 16 kHz PCM; any conversion is owned by the voice subsystem. Core supplies response text only, never audio device access.

## Event and callback expectations

Callbacks are synchronous, ordered and non-blocking from Core's perspective; the voice implementation owns worker threads and UI marshalling. Events are `PartialTranscript`, `FinalTranscript`, `ListeningStarted`, `ListeningStopped`, `SpeechStarted`, `SpeechChunk`, `SpeechFinished`, `Cancelled` and `Error`. The UI must expose microphone/speaking activity and a physical stop control. Wake word remains optional; push-to-talk is the fallback.

## Full Access voice boundary

Full Access enablement and acceptance are Settings-only and typed-only. Spoken `turn on full access` does not open the disclaimer, and a final spoken or transcribed `I understand` is rejected and leaves the mode off; the voice adapter must not present speech as Settings consent. A final transcript whose normalized text is `stop full access` disables Full Access immediately, before cancellation, pending-confirmation or model routing, and clears pending actions. Protected actions still require separate confirmation in Full Access. The wake-pill host must receive Core status and call `PillModel::set_full_access`; this contract does not claim that a running Core-to-pill integration exists.

## Verification required before integration is called complete

English and French final/partial transcripts, accents and technical names; unsupported language rejection; streamed sequence gaps; duplicate finals; cancellation before and during Core execution; barge-in during TTS; ASR/TTS errors; callback backpressure; and proof that no raw audio is retained by Core. Also verify that spoken enablement and acceptance cannot enable Full Access and that final spoken `stop full access` turns it off immediately. Actual ASR/TTS engines, audio devices, latency, WER and Windows behaviour are not implemented or verified by this contract.
