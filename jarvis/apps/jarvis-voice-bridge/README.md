# jarvis-voice-bridge

Connects JARVIS Core (`apps/jarvis`) to the voice subsystem (`services/voice`) through `JARVIS-VOICE-CONTRACT 1`.

- `WorkerSpeechToText` / `WorkerTextToSpeech` implement Core's `SpeechToText` / `TextToSpeech` traits over the voice crate's JSONL stdio worker transport. The GPL TinyASR and eSpeak NG providers run as separate, optional worker executables and are never linked here.
- `voice_cancellation` turns a Core `CancelToken` into a live voice `CancellationToken`.
- `core_error_from_contract` / `contract_error_from_core` map errors; `timeout`, `busy` and `cancelled` round-trip exactly.
- `run_voice_turn` runs one push-to-talk turn: PCM → ASR worker → `JarvisCore::handle_transcription` → TTS worker.
- `jarvis-voice-e2e` (feature `corpus-codecs`) runs that turn with a real `llama-server` model and real workers.

```bash
cargo test --locked
cargo build --release --locked --features corpus-codecs --bins
```

Design, decisions, measurements and limits: [docs/jarvis/VOICE-INTEGRATION.md](../../docs/jarvis/VOICE-INTEGRATION.md).
