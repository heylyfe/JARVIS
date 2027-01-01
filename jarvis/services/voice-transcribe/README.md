# Speech worker for Dictation

`transcribe-worker` turns one recording into text, offline, and speaks the `services/voice` protocol on stdin/stdout.

```
transcribe-worker --model MODEL.gguf --vad SILERO.gguf [--threads N] [--backend cpu|vulkan]
```

- The voice detector runs first. Without speech the speech model is not run and there is no transcript.
- The language must be `en` or `fr`; there is no guessing.
- Vulkan needs `--features vulkan` and the Vulkan SDK at build time. Asking for it without support is an error.
- Recordings are at most 60 seconds, 16 kHz mono, in memory only. When the voice detector finds speech, the speech model gets the whole recording once; cutting it at pauses loses accuracy.

Model files, versions and licences: [Dictation's inventory](../../apps/dictation/THIRD_PARTY.md). Not tested on Windows.
