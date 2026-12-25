# Voice dependency, asset, and licence inventory

Date: 2026-12-20. `lyfe-voice` is `UNLICENSED` and `publish = false`; no LyfeOS redistribution licence is granted here. This is an engineering inventory, not legal advice or a completed source audit.

## GPL isolation decision

The default `services/voice` crate contains no TinyASR or eSpeak NG provider code, features, or dependencies. Real GPL providers are separately built executables:

| Crate | Binary | Declared licence | Canonical interface |
|---|---|---|---|
| `services/voice` | `voice-demo`, `voice-bench`, `voice-mock-worker` | UNLICENSED | GPL-free traits plus JSONL stdio client transport |
| `services/voice-tinyasr` | `tinyasr-worker` | GPL-3.0-or-later | Canonical ASR sessions and explicit one-shot file mode |
| `services/voice-espeak` | `espeak-ng-worker` | GPL-3.0-or-later | Incremental canonical TTS and explicit one-shot file mode |

Each worker has its own manifest and lockfile. The default crate communicates with them using `JARVIS-VOICE-CONTRACT 1`; Core does not need to link either GPL crate. `cargo tree --locked --edges normal,build` and the default SBOM contain no `tinyasr`/`espeak` packages. No direct Core-crate build or Core dependency audit is claimed.

Process separation is an engineering and packaging boundary, **not** a legal conclusion that copyleft obligations disappear. Distributing either worker, its models/data, or a combined application still requires the GPL/source/notice review below.

## Process-tree cleanup

All canonical and legacy worker spawns use `src/process_tree.rs`. Unix workers start in a new process group and cancellation/shutdown signals the whole group with `SIGKILL`. Windows workers are assigned to a Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; termination and job-handle closure kill the job tree. The direct child is also killed/waited as a fallback.

Eleven cross-process integration tests cover canonical cancellation, timeout and connection drop, plus legacy adapter cancellation, timeout and normal exit. Each establishes a worker → child → grandchild chain and checks descendant liveness. All 11 passed on Linux. The same tests compile for `x86_64-pc-windows-msvc`, but Windows Job Object runtime behavior, nested-job restrictions, and handle/link behavior have not been executed on Windows.

## Direct Rust dependencies

Versions are exact in each `Cargo.toml` and resolved in its committed `Cargo.lock`.

### Default `lyfe-voice` crate

| Dependency | Version | Declared licence | Use / verification |
|---|---:|---|---|
| `claxon` | 0.4.3 | Apache-2.0 | Optional pure-Rust FLAC corpus decoding |
| `ogg` | 0.9.2 | BSD-3-Clause | Optional Ogg container decoding |
| `opus-decoder` | 0.1.1 | MIT OR Apache-2.0; ported libopus algorithms carry BSD notice | Optional pure-Rust Opus decoding; no libopus FFI |
| `cpal` | 0.18.2 | Apache-2.0 | Optional native audio; MSVC compile-check only, no physical device test |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | Windows-target Job Object process-tree cleanup; `windows-link` 0.2.1 is transitive |
| `hound` | 3.5.1 | Apache-2.0 | WAV decode/encode; tested |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | Contract/config serialization |
| `serde_json` | 1.0.149 | MIT OR Apache-2.0 | JSON events, worker protocol, and benchmark reports |
| `sha2` | 0.10.9 | MIT OR Apache-2.0 | Corpus/model SHA-256 |
| `tempfile` | 3.27.0 | MIT OR Apache-2.0 | Development dependency only |

### Separate GPL workers

| Dependency | Version | Upstream revision recorded by crate archive | Use |
|---|---:|---|---|
| `tinyasr` | 0.1.0 | `fd0f28d69037f8910ae432377334c790bdc21016` (archive marks dirty) | Real offline English/French ASR in `voice-tinyasr` only |
| `espeak-ng` | 0.3.0 | `6e8bc61b458da5ddfa9b55f13ab565a52d21b375` | Real offline TTS in `voice-espeak` only |
| `espeak-ng-data-phonemes` | 0.3.0 | Same revision, `data-crates/espeak-ng-data-phonemes` | Compile-time phoneme/voice data |
| `espeak-ng-data-dict-en` | 0.3.0 | Same revision, `data-crates/espeak-ng-data-dict-en` | Compile-time English dictionary |
| `espeak-ng-data-dict-fr` | 0.3.0 | Same revision, `data-crates/espeak-ng-data-dict-fr` | Compile-time French dictionary |

All five worker-only packages declare GPL-3.0-or-later. The TinyASR worker enables the default crate's permissive `corpus-codecs` feature for one-shot FLAC/Opus input; this does not add GPL code to the default crate.

## Dependency trees and SBOM scope

Regenerate all three host default-feature normal/build inventories:

```bash
cd services/voice
../../benchmarks/voice/generate-inventory.sh
```

| Scope | Tree | SBOM | Packages |
|---|---|---|---:|
| Default `lyfe-voice` | [dependency-tree.txt](../benchmarks/voice/dependency-tree.txt) | [sbom.json](../benchmarks/voice/sbom.json) | 22; no GPL packages |
| TinyASR worker | [dependency-tree-tinyasr-worker.txt](../benchmarks/voice/dependency-tree-tinyasr-worker.txt) | [sbom-tinyasr-worker.json](../benchmarks/voice/sbom-tinyasr-worker.json) | 30 |
| eSpeak worker | [dependency-tree-espeak-worker.txt](../benchmarks/voice/dependency-tree-espeak-worker.txt) | [sbom-espeak-worker.json](../benchmarks/voice/sbom-espeak-worker.json) | 31 |

These SBOMs are derived from each locked host default-feature normal/build Cargo tree. They exclude development/test, inactive optional, and other-target packages; they are not Windows-binary-specific distribution manifests, vulnerability scans, or licence audits. Local paths are removed. Each SBOM records its own lockfile SHA-256. Cargo may fetch missing locked crate archives for metadata; the script downloads no models, clips, or executables.

Available direct-crate licence/notice texts and attribution READMEs are copied verbatim under [services/voice/notices](../services/voice/notices/README.md), with SHA-256 manifests. This is not a complete transitive notice set; missing eSpeak/Opus/Silero/model notices remain explicit blockers.

## Wake word: Rustpotter removed

Rustpotter 3.0.2 (Apache-2.0, last release 2023) was removed on 2026-12-20. It required Candle 0.2.2, which pulled `zip` 0.6.6 (RUSTSEC-2026-0367/0368/0369/0429/0545/0548) and `memmap2` 0.7.1 (RUSTSEC-2026-0186) with no upstream fix, plus a `half = 2.4.1` compatibility pin. The `rustpotter-provider` feature and the `half` pin are gone.

Replacement: `TemplateWakeWord` in `services/voice/src/wake_word.rs`, LyfeOS's own code with no new dependencies (MFCC features + open-begin DTW against reference WAV clips the owner records). Same technique as Rustpotter's reference mode, written from scratch; no Rustpotter code was copied. Still off by default.

## Explicit model and data downloads

No model, audio clip, executable, DLL, ONNX/TZF/RPW file, or WAV output is committed. `.gitignore` excludes these artifacts and Cargo `target/` storage.

Run the explicit asset fetcher only after approving its sources and licences:

```bash
cd services/voice
../../benchmarks/voice/fetch-assets.sh
```

It requires `curl`, `jq`, `gzip`, and `sha256sum`; stores files under ignored `target/voice-models` and `target/voice-corpus`; is idempotent; verifies compressed/decompressed model hashes plus clip hashes; pins each dataset row offset and ID; and verifies `.partial` downloads before renaming them into place. TinyASR assets are pinned to upstream revision `27a9038d667b49350b529dfcadb45c210f98be75`.

| Asset | Bytes | SHA-256 | Declared terms / status |
|---|---:|---|---|
| TinyASR `en-ru-uk.tzf` | 38,257,705 | `78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69` | GPL-3.0-or-later per upstream; English inference executed on Linux |
| TinyASR `fr-de.tzf` | 37,013,290 | `18d414e8063fc51930fde88790432d1072043f8a23962c494371471d3cdbb4dc` | Same; French inference executed on Linux |
| Silero VAD `silero_vad.onnx` | 2,204,103 | `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31` | Upstream identifies MIT; used only by the TinyASR worker |
| eSpeak engine/data crate archives | 1,512,171 total | Individual hashes in `linux-real-speech.json` | Four compile-time crates, GPL-3.0-or-later; no separate model download or Python runtime |

The deduplicated TinyASR/VAD total is 77,475,098 bytes. Model file size is not total RAM/VRAM. eSpeak's reported byte total is the size of four crate archives, not measured resident memory.

TinyASR's upstream README says models were trained primarily on YODAS v3 (CC BY 3.0) and refers to per-source attribution in the dataset card. Preserve that attribution and review every incorporated source before redistribution. Silero's MIT copyright/license notice must also be preserved. Model downloads are explicit and are never performed by CI, the default build, or the benchmark harness.

## Real-speech evaluation clips

Eight external, ignored test assets are licensed CC BY 4.0: four English and four French, with multiple speakers. They are small smoke clips, not a representative accuracy corpus. Full machine-readable row offsets, references, sizes, hashes, and attribution are in [real-speech.corpus.json](../benchmarks/voice/real-speech.corpus.json).

| Clip | Bytes | SHA-256 | Source and attribution |
|---|---:|---|---|
| English `6930-75918-0000` FLAC | 74,138 | `9ce35224156f071ab58eb7feb8a5ceae600f6f9f353da2a6cbf797b6b1ac8a23` | LibriSpeech row 0; speaker 6930/chapter 75918 |
| English `260-123288-0018` FLAC | 68,851 | `0ed15058018063a7fc8c7707fc24686919c0dfbfe8cc21276e5d121a4ff9f7d9` | LibriSpeech row 250; speaker 260/chapter 123288 |
| English `8455-210777-0029` FLAC | 61,765 | `289ad7e37196db91419a006a00b121b4ccb7eba5980b02be4941e174c3d201c4` | LibriSpeech row 1001; speaker 8455/chapter 210777 |
| English `1580-141083-0051` FLAC | 44,591 | `3f7d90044d1a1ec56c95e9f0ec7a5bd1f1914259b6441148ea2991a341950b77` | LibriSpeech row 2000; speaker 1580/chapter 141083 |
| French `1406_1028_000000` Opus | 71,137 | `d23790461cd6c2d451c00385fc960db094ca0628754c56f991b507d2b63fcdc1` | MLS French test row 0; speaker 1406/chapter 1028 |
| French `1406_1028_000019` Opus | 43,822 | `c5e9b36ba07460b15c226a1f572790627543af6c647785dbaca05dfc25fa2c63` | MLS French test row 19; speaker 1406/chapter 1028 |
| French `296_1028_000005` Opus | 45,205 | `22f4b9815684f199c685dea6ba152338745154f32aac696e950b018b40b2ab9e` | MLS French test row 69; speaker 296/chapter 1028 |
| French `296_1028_000028` Opus | 42,768 | `e5e29c05305c667aca82ace757cdd7954aa91259f38e0fde59daa79edebacc87` | MLS French test row 92; speaker 296/chapter 1028 |

Sources: [openslr/librispeech_asr](https://huggingface.co/datasets/openslr/librispeech_asr) and [facebook/multilingual_librispeech](https://huggingface.co/datasets/facebook/multilingual_librispeech), including LibriSpeech/Multilingual LibriSpeech and LibriVox attribution. When redistributing clips or adaptations, retain creator/dataset attribution, source links, the [CC BY 4.0 licence](https://creativecommons.org/licenses/by/4.0/), and a change notice. Benchmark use decodes/resamples audio; the demo also segments it. The fetcher obtains temporary signed download URLs from the dataset API at run time; those URLs are not committed or printed. Sanitized metadata remains in ignored `target/` storage.

## Copyleft, notices, and redistribution blockers

- **TinyASR:** upstream explicitly states GPL-3.0-or-later for the library and model files and asks distributors to release application source. Distributing the worker/models requires explicit copyleft approval, corresponding-source/source-offer analysis, licence texts, and model/dataset attribution.
- **eSpeak NG:** the pure-Rust implementation does not avoid GPL obligations. The engine and data crates declare GPL-3.0-or-later. Their inspected crate archives contain no standalone licence/notice files, so exact upstream copyright, licence, data, dictionary, and voice notices must be obtained and preserved before distribution. This remains a blocker.
- **Opus:** `opus-decoder` declares MIT OR Apache-2.0, but its inspected archive omits referenced licence files. Its README states that it ports BSD-3-Clause libopus algorithms. Obtain and preserve both crate licence texts and libopus `COPYING`/copyright notice before distribution.
- **Claxon/Ogg:** Apache-2.0 and BSD-3-Clause respectively; preserve upstream and transitive notices.
- **Silero VAD:** MIT; preserve its copyright and permission notice.
- **Wake-word reference recordings:** the owner's own voice clips; keep them out of Git like any personal recording.
- **CC BY clips:** attribution and change notices are required; CC BY does not licence the models or code.

Before any distribution, preserve all upstream licence/notice files, generate binary-specific SBOMs for the default application and each worker, review transitive licences/build scripts, record exact model/voice hashes, and obtain explicit copyleft approval. Missing archive notices must be resolved rather than invented here.

## Other candidate assets

Sherpa-ONNX, Pocket TTS, Kokoro, Piper, openWakeWord, and Rustpotter models are not downloaded or committed. Their runtime, checkpoint, voice, dataset, and redistribution terms remain asset-specific review gates. Sherpa-ONNX build-script downloads must be replaced by pinned, verified local archives/libraries for production builds.

## Python and native runtime

The implemented worker-based TinyASR + eSpeak NG + FLAC/Opus path has no mandatory Python, FFmpeg, CUDA, or libopus FFI runtime dependency. It is CPU-first and offline after explicit asset installation. Native-process adapters can launch other programs, but pointing them at Python would violate the application requirement and is not an approved configuration. Windows packaging, ACLs, DLL/runtime provenance, and physical audio remain unverified.
