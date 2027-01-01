# Speech stack SBOM

This list covers the speech-to-text stack added for issue #23. It names every
shipped worker and model, its source, pinned revision or hash, size and licence.
Model files are downloaded on demand from Hugging Face at the pinned revision;
none of the speech models is stored in Git. The release zips carry only the
two Silero VAD files and the TinyASR English model listed below.

## Workers and runtime

| Component | Where it comes from | Licence | Notes |
|---|---|---|---|
| `voice-transcribe` (`transcribe-worker`, `transcribe-worker.exe`) | First-party source in this repository at `jarvis/services/voice-transcribe`, built for each release. | Repository code is `UNLICENSED`; no new licence is granted. | Speaks the `ServedRequest`/`ServedReply` JSON lines with `--serve`. Built with CMake and a C++ compiler. |
| `transcribe-cpp` 0.6.0 / `transcribe-cpp-sys` 0.6.0 / `transcribe-cpp-types` 0.6.0 | crates.io, https://github.com/handy-computer/transcribe.cpp | MIT (`TRANSCRIBE-CPP-LICENSE`) | C/C++ ggml inference and the Rust bindings; includes ggml under MIT. CPU backend only in JARVIS (no CUDA, no Vulkan build). |
| `voice-tinyasr` (`tinyasr-worker`, `tinyasr-worker.exe`) | First-party source at `jarvis/services/voice-tinyasr`; uses `tinyasr` 0.1.0 (GPL-3.0-or-later). | Worker source `UNLICENSED`; `tinyasr` and model GPL-3.0-or-later (`TINYASR-LICENSE`). | Separate process, kept as the fallback and the TinyASR choice. |
| `voice-espeak` (`espeak-ng-worker`, `espeak-ng-worker.exe`) | First-party source at `jarvis/services/voice-espeak`; uses `espeak-ng` 0.3.0. | GPL-3.0-or-later (`ESPEAK-NG-LICENSE`). | Separate process; French and English speech output. |
| `serde_json` 1.0.157 | crates.io, https://github.com/serde-rs/json | MIT OR Apache-2.0 | JSON lines in `transcribe-worker --serve`. |

## Speech models in the Listening list

| Choice (Settings id) | File | Source and pinned revision | Size (bytes) | SHA-256 | Licence | Memory |
|---|---|---|---:|---|---|---:|
| Cohere Transcribe 2 Nano (`cohere-transcribe-2-nano`, default) | `cohere-transcribe-2.0-nano-Q8_0.gguf` | https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf revision `e964315c3683c5c767418452ccce0819f455ac11` | 527,797,280 | `2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89` | Apache-2.0 (`APACHE-2.0-LICENSE`) | about 0.7 GB |
| Cohere Transcribe 2 (`cohere-transcribe-2`) | `cohere-transcribe-2.0-Q8_0.gguf` | https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf revision `c5ee570b152bafdede71a08da15a10526d889209` | 2,352,361,856 | `5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca` | Apache-2.0 (`APACHE-2.0-LICENSE`) | about 2.4 GB |
| Qwen3-ASR 1.7B (`qwen3-asr-1.7b`) | `Qwen3-ASR-1.7B-Q8_0.gguf` | https://huggingface.co/handy-computer/Qwen3-ASR-1.7B-gguf revision `0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f` | 2,185,030,624 | `9a0d81792dfea2d5f278b8a63deb3ea6e02139ce42c2301f32ea19c4f77526b7` | Apache-2.0 (`APACHE-2.0-LICENSE`) | about 2.5 GB |
| Parakeet Ultra (`parakeet-ultra`) | `parakeet-ultra-Q8_0.gguf` | https://huggingface.co/handy-computer/parakeet-ultra-gguf revision `a1539be1b849ea7463b88343e5277b373d0c4ea9` | 740,363,168 | `007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59` | CC-BY-4.0 (`CC-BY-4.0-LICENSE`) | about 1.2 GB |
| TinyASR (`tinyasr`, included) | `en-ru-uk.tzf` (English) | https://huggingface.co/TelegramMessenger/TinyASR | 38,257,705 | `78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69` | GPL-3.0-or-later (`TINYASR-LICENSE`) | about 0.14 GB |

Parakeet Ultra cannot be told which language to expect, so Settings does not
offer it as the French choice. The optional French TinyASR model `fr-de.tzf`
is not shipped or downloaded; see `docs/THIRD_PARTY.md`.

## Silero VAD models

| File | Source and pinned revision | Size (bytes) | SHA-256 | Licence | Use |
|---|---|---|---:|---|---|---|
| `silero_vad.onnx` | https://huggingface.co/TelegramMessenger/TinyASR `models/silero_vad.onnx.gz` revision `main` | 2,204,103 | `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31` | MIT (`SILERO-VAD-LICENSE`) | TinyASR worker VAD |
| `silero-vad-v6.2-F32.gguf` | https://huggingface.co/handy-computer/silero-vad-v6.2-gguf revision `a9b2d61c20ae4ddf3644edb34969e8185a485448` | 1,241,056 | `0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6` | MIT (`SILERO-VAD-LICENSE`) | `transcribe-worker` silence gate; shipped in `voice/` |

The VAD is a gate only: silence and quiet noise never reach a speech model,
and a recording that contains speech goes to the model whole, once.

## Downloads and checks

The Settings app downloads speech models into `<models folder>/speech/` with
the existing download manager. It checks free disk space (256 MB reserve), the
pinned byte size and the SHA-256 before placing the file, resumes partial
files, and removes broken files. A missing, half-downloaded or damaged model,
or a missing worker, falls back to TinyASR in plain words in Settings and in
the host log.
