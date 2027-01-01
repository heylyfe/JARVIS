# Upstream audit

Record exact URL, commit, license, redistribution obligations, notices, dependencies, security, maintenance, performance and fork/integrate/build rationale. Reject unclear provenance. Maintain SBOM and attribution. No proprietary Windows binaries or unlicensed assets.

## Jarvis voice workers and models (Windows and Linux release zips, 2026-12-27)

Both release zips (`Jarvis-v0.3.13-windows-x64.zip` and `Jarvis-v0.3.13-linux-x64.zip`) carry three separate worker programs and the English TinyASR plus two Silero VAD models for `jarvis-host`:

- `voice/tinyasr-worker.exe` (Windows) and `voice/tinyasr-worker` (Linux): built at tag `v0.3.13` from `jarvis/services/voice-tinyasr` in this repository. They use the `tinyasr` 0.1.0 crate (GPL-3.0-or-later, https://github.com/dkaraush/tinyasr, crate revision `fd0f28d69037f8910ae432377334c790bdc21016`, model repository https://huggingface.co/TelegramMessenger/TinyASR). The workers' own source is in this repository at tag `v0.3.13`; the corresponding `tinyasr` source is in its public repository and crates.io archive.
- `voice/espeak-ng-worker.exe` (Windows) and `voice/espeak-ng-worker` (Linux): built at tag `v0.3.13` from `jarvis/services/voice-espeak` in this repository. They use `espeak-ng` 0.3.0 with bundled English and French data (GPL-3.0-or-later, https://github.com/eugenehp/espeak-ng-rs, crate revision `6e8bc61b458da5ddfa9b55f13ab565a52d21b375`, upstream eSpeak NG https://github.com/espeak-ng/espeak-ng). The workers' own source is in this repository at tag `v0.3.13`.
- `voice/en-ru-uk.tzf`: TinyASR English/Russian/Ukrainian quantized model from https://huggingface.co/TelegramMessenger/TinyASR (file `models/en-ru-uk.tzf.gz`), 38,257,705 bytes, SHA-256 `78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69`, GPL-3.0-or-later. It was trained primarily on YODAS v3 (ESPnet, CC BY 3.0, https://huggingface.co/datasets/espnet/yodas3); see the dataset card for per-source attribution.
- `voice/silero_vad.onnx`: Silero VAD from https://github.com/snakers4/silero-vad (also in the TinyASR repository), 2,204,103 bytes, SHA-256 `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31`, MIT (Copyright (c) 2020-present Silero Team).

- `voice/transcribe-worker.exe` (Windows) and `voice/transcribe-worker` (Linux): built from `jarvis/services/voice-transcribe` in this repository with CMake and a C++ compiler. They use `transcribe-cpp` 0.6.0, `transcribe-cpp-sys` 0.6.0 and `transcribe-cpp-types` 0.6.0 (MIT, https://github.com/handy-computer/transcribe.cpp, which includes ggml under MIT), built for the CPU only (no CUDA, no Vulkan). The worker's own source is in this repository. Its JSON lines with `--serve` match `ServedRequest`/`ServedReply` in `jarvis/services/voice/src/asr/served.rs`.
- `voice/silero-vad-v6.2-F32.gguf`: Silero VAD GGUF from https://huggingface.co/handy-computer/silero-vad-v6.2-gguf at revision `a9b2d61c20ae4ddf3644edb34969e8185a485448`, 1,241,056 bytes, SHA-256 `0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6`, MIT (Silero Team). It gates every `transcribe-worker` request; silence and quiet noise never reach a speech model, and a recording with speech goes to the model whole, once.

Settings → Brain → Listening offers five speech choices: Cohere Transcribe 2 Nano (default), Cohere Transcribe 2, Qwen3-ASR 1.7B, Parakeet Ultra and TinyASR. The four transcribe.cpp models are downloaded on demand into `<models folder>/speech/` after a size and SHA-256 check, not stored in Git:
- Cohere Transcribe 2 Nano: `cohere-transcribe-2.0-nano-Q8_0.gguf` from https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf revision `e964315c3683c5c767418452ccce0819f455ac11`, 527,797,280 bytes, SHA-256 `2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89`, Apache-2.0.
- Cohere Transcribe 2: `cohere-transcribe-2.0-Q8_0.gguf` from https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf revision `c5ee570b152bafdede71a08da15a10526d889209`, 2,352,361,856 bytes, SHA-256 `5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca`, Apache-2.0.
- Qwen3-ASR 1.7B: `Qwen3-ASR-1.7B-Q8_0.gguf` from https://huggingface.co/handy-computer/Qwen3-ASR-1.7B-gguf revision `0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f`, 2,185,030,624 bytes, SHA-256 `9a0d81792dfea2d5f278b8a63deb3ea6e02139ce42c2301f32ea19c4f77526b7`, Apache-2.0.
- Parakeet Ultra: `parakeet-ultra-Q8_0.gguf` from https://huggingface.co/handy-computer/parakeet-ultra-gguf revision `a1539be1b849ea7463b88343e5277b373d0c4ea9`, 740,363,168 bytes, SHA-256 `007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59`, CC-BY-4.0. It cannot be told which language to expect, so Settings does not offer it as the French choice.
- TinyASR stays its own GPL-3.0-or-later worker and the included `en-ru-uk.tzf` English model.

The workers run as separate processes over stdio and are not linked into the Jarvis programs. Full licence texts are in `TINYASR-LICENSE`, `ESPEAK-NG-LICENSE`, `SILERO-VAD-LICENSE`, `APACHE-2.0-LICENSE`, `CC-BY-4.0-LICENSE` and `TRANSCRIBE-CPP-LICENSE`, and the Rust dependency notices are kept in `jarvis/services/voice/notices/` in the source repository. Both zips include those licence files and `SBOM.md`; the speech stack list is in `docs/SBOM.md`. Both `install.ps1` and `install.sh` check the two model files by pinned size and SHA-256 and check the workers are present before installation. If a chosen model or worker is missing, half downloaded or broken, JARVIS falls back to TinyASR and says so in plain words in Settings and in the log. French speech works with the bundled eSpeak NG data and with Cohere Nano, Cohere Transcribe 2 and Qwen3-ASR 1.7B when their model is downloaded. The French TinyASR pack (`fr-de.tzf`, SHA-256 `18d414e8063fc51930fde88790432d1072043f8a23962c494371471d3cdbb4dc`, GPL-3.0-or-later) is not shipped in either zip; add it and pass `--tinyasr-french-model` to `jarvis-host` to listen in French with TinyASR.

The Linux `jarvis-host.bin` loads the system ALSA library `libasound.so.2` at runtime (LGPL-2.1, https://github.com/alsa-project/alsa-lib); the library is not bundled. The `jarvis-host` launcher in the Linux zip checks for it and prints the package install hint when it is missing. The Linux settings and desktop-agent programs do not link ALSA.

## apps/sketch (clean-room crate, Phase A)
Clean-room painting application; no Krita, Clip Studio Paint, Procreate, Aseprite, MyPaint, Paint.NET, GIMP, Photopea, or Microsoft code, brush files, icons, UI art, models, or media copied. Direct dependencies are `png` 0.18.1 (MIT OR Apache-2.0, https://github.com/image-rs/image-png), `zip` 9.10.0 with deflate only (MIT, https://github.com/zip-rs/zip2), `tiny-skia` 0.12.0 for anti-aliased shapes only (BSD-3-Clause, https://github.com/linebender/tiny-skia), Windows-only `windows-sys` 0.61.2 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs), and `serde`/`serde_json` for required brush and recovery JSON. First-party Settings and design-token crates are reused. Zip 9.10.0 requires Rust 1.89 despite the requested manifest rust-version 1.85; this is documented rather than hidden. Full exact inventory, obligations, rationale, and reproduction commands: [apps/sketch/SBOM.md](../apps/sketch/SBOM.md). Exact redistribution notices: [apps/sketch/NOTICES.md](../apps/sketch/NOTICES.md). No GPL/LGPL/AGPL/SSPL metadata appears. Runtime license elections are MIT/MIT-0/Apache-2.0/BSD; Unicode-3.0 is confined to the recorded build-only proc-macro graph and is not linked into `sketch.exe`.

### Licence and notice rules used below

Sketch elects **MIT** where a package offers MIT as an alternative. MIT requires retention of its copyright and permission notice. Apache-2.0 requires its license and any NOTICE; BSD requires copyright/conditions/disclaimer retention and BSD-3-Clause also requires the non-endorsement condition; Zlib requires notice retention and alteration marking; Unicode-3.0 requires its copyright/license notices. `AND` expressions apply in full. Crates are unmodified. Exact upstream notices are collected in `NOTICES.md`; upstream links below identify the source of each notice.

The runtime binary uses only MIT, MIT-0, Apache-2.0, or BSD license choices. `unicode-ident` has a Unicode-3.0 AND expression but is **build-only**, like the other proc-macro crates; it is not linked into `sketch.exe`. Its notice is still recorded for source/build redistribution. If the owner intends the allowed-license list to govern build tools as well as the binary, that transitive build dependency needs explicit review rather than an assumption.

### First-party path graph

| Package | Version | Declared licence | Why |
|---|---:|---|---|
| `sketch` | 0.1.0 | Undeclared | Root app; repository licensing remains an owner decision. |
| `settings` | 0.1.0 | MIT | Typed persistent per-user preferences and shared appearance theme. |
| `design-tokens` | 0.1.0 | Undeclared | Canonical Paper/Ink/Cobalt colours and light/dark/high-contrast roles. Undeclared metadata is not a redistribution grant. |
| `clipboard-config` | 0.1.0 | MIT | Existing Settings path graph; Sketch does not use clipboard formats. |
| `screenshot-config` | 0.1.0 | MIT | Existing Settings path graph; Sketch does not reuse Screenshot capture policy. |

### Third-party and build packages

“Runtime” means linked into the app on the listed target. “Build” means proc-macro/build support and not linked into `sketch.exe`. “Both” means present in the resolved Linux and Windows metadata graphs. Every row records its upstream, exact version, licence, obligation/notices, and reason for inclusion.

| Package | Version | Target | Declared licence | Upstream | Obligations and notices | Why used |
|---|---:|---|---|---|---|---|
| `adler2` | 2.0.1 | Both | 0BSD OR MIT OR Apache-2.0 | [oyvindln/adler2](https://github.com/oyvindln/adler2) | MIT elected; retain MIT notice in `NOTICES.md`. | Adler-32 for resolved DEFLATE backends. |
| `arrayref` | 0.3.9 | Both | BSD-2-Clause | [droundy/arrayref](https://github.com/droundy/arrayref) | Retain BSD copyright/conditions/disclaimer. | Fixed-size array references in tiny-skia. |
| `arrayvec` | 0.7.9 | Both | MIT OR Apache-2.0 | [bluss/arrayvec](https://github.com/bluss/arrayvec) | MIT elected; retain notice. | Bounded arrays in tiny-skia-path. |
| `bitflags` | 2.13.2 | Both | MIT OR Apache-2.0 | [bitflags/bitflags](https://github.com/bitflags/bitflags) | MIT elected; retain notice. | Feature flags in compression/graph crates. |
| `bytemuck` | 1.25.2 | Both | Zlib OR Apache-2.0 OR MIT | [Lokathor/bytemuck](https://github.com/Lokathor/bytemuck) | MIT elected; retain notice. | Checked pixel-slice conversions in tiny-skia. |
| `cfg-if` | 1.0.5 | Both | MIT OR Apache-2.0 | [rust-lang/cfg-if](https://github.com/rust-lang/cfg-if) | MIT elected; retain notice. | Conditional compilation in dependencies. |
| `constant_time_eq` | 0.6.2 | Both | CC0-1.0 OR MIT-0 OR Apache-2.0 | [cesarb/constant_time_eq](https://codeberg.org/cesarb/constant_time_eq) | MIT-0 elected; no attribution required, notice kept anyway. | Zip 9.10 dependency (password comparison code; no AES feature enabled). |
| `crc32fast` | 1.5.6 | Both | MIT OR Apache-2.0 | [srijs/rust-crc32fast](https://github.com/srijs/rust-crc32fast) | MIT elected; retain notice. | PNG and zip chunk CRCs. |
| `equivalent` | 1.0.3 | Both | Apache-2.0 OR MIT | [indexmap-rs/equivalent](https://github.com/indexmap-rs/equivalent) | MIT elected; retain notice. | Key equivalence for indexmap. |
| `fdeflate` | 0.3.7 | Both | MIT OR Apache-2.0 | [image-rs/fdeflate](https://github.com/image-rs/fdeflate) | MIT elected; retain notice. | DEFLATE implementation in the resolved PNG graph. |
| `flate2` | 1.1.11 | Both | MIT OR Apache-2.0 | [rust-lang/flate2-rs](https://github.com/rust-lang/flate2-rs) | MIT elected; retain notice. | Deflate-only zip compression and PNG compression. |
| `getrandom` | 0.4.4 | Both | MIT OR Apache-2.0 | [rust-random/getrandom](https://github.com/rust-random/getrandom) | MIT elected; retain notice. | Zip 9.10 dependency. |
| `hashbrown` | 0.17.2 | Both | MIT OR Apache-2.0 | [rust-lang/hashbrown](https://github.com/rust-lang/hashbrown) | MIT elected; retain notice. | Hash storage used by indexmap. |
| `indexmap` | 2.15.0 | Both | Apache-2.0 OR MIT | [indexmap-rs/indexmap](https://github.com/indexmap-rs/indexmap) | MIT elected; retain notice. | Ordered/indexed zip entries. |
| `itoa` | 1.0.19 | Both | MIT OR Apache-2.0 | [dtolnay/itoa](https://github.com/dtolnay/itoa) | MIT elected; retain notice. | Integer formatting for serde_json. |
| `libc` | 0.2.192 | Linux | MIT OR Apache-2.0 | [rust-lang/libc](https://github.com/rust-lang/libc) | MIT elected; retain notice. | `getrandom` on Linux. |
| `log` | 0.4.35 | Both | MIT OR Apache-2.0 | [rust-lang/log](https://github.com/rust-lang/log) | MIT elected; retain notice. No logger or telemetry is installed. | tiny-skia logging facade. |
| `memchr` | 2.8.4 | Both | Unlicense OR MIT | [BurntSushi/memchr](https://github.com/BurntSushi/memchr) | MIT elected; retain MIT notice. | Byte searching in JSON/zip support. |
| `miniz_oxide` | 0.8.9 | Both | MIT OR Zlib OR Apache-2.0 | [Frommi/miniz_oxide](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) | MIT elected; retain notice. | Resolved DEFLATE backend version. |
| `miniz_oxide` | 0.9.1 | Both | MIT OR Zlib OR Apache-2.0 | [Frommi/miniz_oxide](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) | MIT elected; retain notice. | Second resolved DEFLATE backend version. |
| `png` | 0.18.1 | Both | MIT OR Apache-2.0 | [image-rs/image-png](https://github.com/image-rs/image-png) | MIT elected; retain notice. | PNG decode/encode and OpenRaster layers. |
| `proc-macro2` | 1.0.107 | Build | MIT OR Apache-2.0 | [dtolnay/proc-macro2](https://github.com/dtolnay/proc-macro2) | MIT elected; retain notice for build/source redistribution. | Serde derive support; not linked into the app. |
| `quote` | 1.0.47 | Build | MIT OR Apache-2.0 | [dtolnay/quote](https://github.com/dtolnay/quote) | MIT elected; retain notice for build/source redistribution. | Proc-macro token generation. |
| `rustversion` | 1.0.23 | Build | MIT OR Apache-2.0 | [dtolnay/rustversion](https://github.com/dtolnay/rustversion) | MIT elected; retain notice. | Build-only, via `constant_time_eq`. |
| `serde` | 1.0.230 | Both | MIT OR Apache-2.0 | [serde-rs/serde](https://github.com/serde-rs/serde) | MIT elected; retain notice. | Brush and recovery serialisation; Settings reuse. |
| `serde_core` | 1.0.230 | Both | MIT OR Apache-2.0 | [serde-rs/serde](https://github.com/serde-rs/serde) | MIT elected; retain notice. | Serde implementation support. |
| `serde_derive` | 1.0.230 | Build | MIT OR Apache-2.0 | [serde-rs/serde](https://github.com/serde-rs/serde) | MIT elected; retain notice for build/source redistribution. | Derive macros; not linked into the app. |
| `serde_json` | 1.0.157 | Both | MIT OR Apache-2.0 | [serde-rs/json](https://github.com/serde-rs/json) | MIT elected; retain notice. | Brush JSON and recovery metadata. |
| `simd-adler32` | 0.3.10 | Both | MIT | [mcountryman/simd-adler32](https://github.com/mcountryman/simd-adler32) | Retain MIT notice. | SIMD Adler-32 in resolved compression graph. |
| `strict-num` | 0.1.1 | Both | MIT | [RazrFalcon/strict-num](https://github.com/RazrFalcon/strict-num) | Retain MIT notice. | Numeric conversions in tiny-skia-path. |
| `syn` | 2.0.119 | Build | MIT OR Apache-2.0 | [dtolnay/syn](https://github.com/dtolnay/syn) | MIT elected; retain notice. | Build-only, via `zeroize_derive`. |
| `syn` | 3.0.10 | Build | MIT OR Apache-2.0 | [dtolnay/syn](https://github.com/dtolnay/syn) | MIT elected; retain notice for build/source redistribution. | Derive parsing; not linked into the app. |
| `tiny-skia` | 0.12.0 | Both | BSD-3-Clause | [linebender/tiny-skia](https://github.com/linebender/tiny-skia) | Retain Google/Yevhenii Reizner copyright, BSD conditions/disclaimer, and non-endorsement term in `NOTICES.md`. | Anti-aliased shapes only. |
| `tiny-skia-path` | 0.12.0 | Both | BSD-3-Clause | [linebender/tiny-skia](https://github.com/linebender/tiny-skia/tree/master/path) | Same BSD-3-Clause notice preserved in `NOTICES.md`. | Path geometry for those shapes. |
| `typed-path` | 0.13.0 | Both | MIT OR Apache-2.0 | [chipsenkbeil/typed-path](https://github.com/chipsenkbeil/typed-path) | MIT elected; retain notice. | Platform-independent zip entry paths. |
| `unicode-ident` | 1.0.27 | Build | (MIT OR Apache-2.0) AND Unicode-3.0 | [dtolnay/unicode-ident](https://github.com/dtolnay/unicode-ident) | MIT election plus Unicode-3.0 notices retained for build/source redistribution; not linked into the app. | Proc-macro identifiers. |
| `windows-link` | 0.2.1 | Windows runtime | MIT OR Apache-2.0 | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) | MIT elected; retain notice. | Import-library linking for windows-sys. |
| `windows-sys` | 0.61.2 | Windows runtime | MIT OR Apache-2.0 | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) | MIT elected; retain notice. | Documented Win32 pointer/GDI/DPI/dialog/window APIs. |
| `zeroize` | 1.9.2 | Both | Apache-2.0 OR MIT | [RustCrypto/utils](https://github.com/RustCrypto/utils) | MIT elected; retain notice. | Zip 9.10 dependency. |
| `zeroize_derive` | 1.5.0 | Build | Apache-2.0 OR MIT | [RustCrypto/utils](https://github.com/RustCrypto/utils) | MIT elected; retain notice. | Build-only proc-macro for `zeroize`. |
| `zip` | 9.10.0 | Both | MIT | [zip-rs/zip2](https://github.com/zip-rs/zip2) | Retain MIT notice. | OpenRaster zip with deflate only. |
| `zmij` | 1.0.23 | Both | MIT | [dtolnay/zmij](https://github.com/dtolnay/zmij) | Retain MIT notice. | Float formatting for serde_json. |

No GPL, LGPL, AGPL, or SSPL expression appears in the resolved metadata. No crate source is vendored into this repository. `NOTICES.md` must accompany binary redistribution. Advisory scanning and source-security review are separate release gates; no clean-bill claim is made here.

## apps/archive (clean-room crate, 2026-12-20)
Clean-room safe-extraction library written for LyfeOS; no upstream code copied. Direct dependencies: `zip` 9.10.0 (MIT, https://github.com/zip-rs/zip2), `tar` 0.4.47 (MIT OR Apache-2.0, https://github.com/alexcrichton/tar-rs), `flate2` 1.1.11 (MIT OR Apache-2.0, https://github.com/rust-lang/flate2-rs) with the `zlib-rs` 0.6.10 backend (Zlib, https://github.com/trifectatechfoundation/zlib-rs), `sevenz-rust2` 0.28.0 (Apache-2.0, https://github.com/hasenbanck/sevenz-rust, the maintained fork of the unmaintained `sevenz-rust`; upgraded 2026-12-20 after `cargo audit` flagged zip 4.6.1 and sevenz-rust 0.6.1), `sha2` 0.10.9 (MIT OR Apache-2.0, https://github.com/RustCrypto/hashes). Full per-crate licence audit of the resolved trees for linux and windows-msvc targets: [apps/archive/DEPENDENCIES.md](../apps/archive/DEPENDENCIES.md). No GPL/LGPL/AGPL code; all pure Rust. Rationale: roadmap P2 Archive requires safe extraction with traversal/symlink/bomb protection; reviewed candidates (7-Zip, ArchiveRclick) are C++/UI-integrated, so a small audited Rust library is the integration point.

## apps/setup (first-party crate, 2026-12-20)
First-party per-user install, uninstall and shell-integration core; no upstream installer code copied and nothing forked. Direct dependencies: `serde` 1.0, `serde_json` 1.0, `sha2` 0.10, `hex` 0.4 (MIT OR Apache-2.0), `ed25519-dalek` 2.2 (BSD-3-Clause, verifying key type), `windows` =0.101.0 on Windows only (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs, same pin as Audio/Workspaces/Notifications). Reuses the in-repo `updater-core` through its public API for signatures, hashes and layout checks. `apps/setup/launcher` (`launch.exe`) uses only `serde`, `serde_json` and, on Windows, `windows` =0.101.0. `apps/setup/cli` (`setup.exe`) uses only the in-repo `setup` crate, `ed25519-dalek` 2.2, `hex` 0.4 and, on Windows, `windows` =0.101.0. `apps/setup/pack` (`pack`, build machine only, never shipped) uses `updater-core`, `ed25519-dalek` 2.2, `rand_core` 0.6 with `getrandom`, `semver` 1.0, `serde_json`, `sha2`, `hex` (all MIT OR Apache-2.0 except ed25519-dalek BSD-3-Clause). Full locked list: [apps/setup/DEPENDENCIES.md](../apps/setup/DEPENDENCIES.md). No GPL, LGPL-only or AGPL code. Packaging formats evaluated but not used: MSIX (Microsoft, no code taken) and the WiX Toolset (MS-RL; v6+ adds the paid Open Source Maintenance Fee, https://docs.firegiant.com/wix/osmf/); rationale in docs/setup/DESIGN.md.

## apps/recovery (first-party crate, 2026-12-20)
First-party verified repair and rollback core; no upstream code copied and nothing forked. Direct dependencies: `serde` 1.0 and `serde_json` 1.0 (MIT OR Apache-2.0, journal lines), `sha2` 0.10 (MIT OR Apache-2.0, plan fingerprint), and for the Updater adapter `ed25519-dalek` 2.2 (BSD-3-Clause, verifying key type) and `semver` 1.0 (MIT OR Apache-2.0). It reuses the in-repo `settings` and `updater-core` crates through their public APIs. Full locked list: [apps/recovery/DEPENDENCIES.md](../apps/recovery/DEPENDENCIES.md). No GPL, LGPL-only or AGPL code. Rationale: Recovery must judge every step by re-reading the state owned by Settings and the Updater, so it builds on their APIs rather than an external recovery tool.

## apps/workspaces (first-party crate, 2026-12-20)
First-party layout engine; no upstream code copied. Idea reference: PowerToys FancyZones, https://github.com/microsoft/PowerToys commit `956d363754a5f3b2fb8bc5a2fdcc3c41fe4c0707`, MIT (no notice owed, nothing copied; rationale in [docs/workspaces/DESIGN.md](workspaces/DESIGN.md)). Round 2 also consulted, for ideas only (no code): komorebi v0.1.41 (Komorebi License 2.0, source-available, not reusable), GlazeWM v3.10.1 (GPL-3.0), AquaSnap 1.24.1 (proprietary), VirtualDesktopAccessor and MScholtes/VirtualDesktop (MIT); details in [docs/workspaces/RESEARCH.md](workspaces/RESEARCH.md). Round 2 added no dependencies. Direct dependencies: `serde` 1.0.230 (MIT OR Apache-2.0, https://github.com/serde-rs/serde), `toml` 0.9.12 (MIT OR Apache-2.0, https://github.com/toml-rs/toml), Windows only `windows` 0.101.0 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs). Resolved tree from `apps/workspaces/Cargo.lock` (linux + windows-msvc): proc-macro2 1.0.107, quote 1.0.47, serde_core/serde_derive 1.0.230, serde_spanned 1.1.3, syn 2.0.119 and 3.0.10, toml_datetime 0.7.5, toml_parser 1.1.7, toml_writer 1.2.0, windows-* 0.101.0 support crates (all MIT OR Apache-2.0); unicode-ident 1.0.27 ((MIT OR Apache-2.0) AND Unicode-3.0); winnow 0.7.15 and 1.0.5 (MIT). No GPL, LGPL or AGPL. The window (`apps/workspaces/app`) also uses `serde_json` 1.0.157 with `preserve_order`, so that an agent's settings file keeps its order; that adds `indexmap` 2.15.0, `hashbrown` 0.17.2, `equivalent` 1.0.3 (MIT OR Apache-2.0) and `foldhash` 0.2.0 (Zlib). Idea reference for settling chats: T3 Code, https://github.com/pingdotgg/t3code, MIT (nothing copied, no notice owed). Parked windows, picture in picture, the drop-down terminal, the task board in Notepad and Review are ideas from Tern, https://github.com/stencil-hq/tern commit `5469cf783ef37901c43b1e089309afcd369fa484`, MIT (nothing copied, no notice owed).

## apps/browser-setup (first-party crate, 2026-12-22)
Installs Brave on request through WinGet (`Brave.Brave`, MPL-2.0, https://brave.com, newest version at install time) and sets Brave's own policies. Integrated, not forked: nothing of Brave is bundled, changed or redistributed, so no notices are owed. Rust dependencies: `design-tokens` (first-party, brings `serde_json`) and `windows-sys` 0.61.2 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs). Details: [apps/browser-setup/README.md](../apps/browser-setup/README.md).

## Echo desktop agent (external app, integrated by protocol, 2026-12-21)
https://github.com/deegolol/echo, commit `7b57c7d4aa9463981968cca895da0ef5b35f9e6d` (brain 0.3.0, app 1.0.5), MIT (Copyright (c) 2026 Freefall contributors; Copyright (c) 2026 deegolol and Echo contributors; built on https://github.com/walidboulanouar/freefall, MIT). Integrate, not fork: Workspaces' `EchoAgent` speaks Echo's documented loopback `run_task` JSON line; no Echo code is copied, linked or shipped, so no notice is owed. Echo itself bundles a Python runtime, llama.cpp (MIT), Parakeet v3 (CC-BY-4.0), Kokoro-82M (Apache-2.0), Echo Vision 1 (Apache-2.0) and states zero vendored GPL; optional Piper/espeak-ng (GPL-3.0) run as separate packages. Workspaces added `serde_json` 1.0.157 (MIT OR Apache-2.0). Reason: free open-source Skydive-style agent for a project's last step; kept optional because it needs Python and a cloud planner key. Details: [docs/workspaces/ECHO.md](workspaces/ECHO.md).

## apps/desktop-agent and third_party/echo-gate (Echo port, started 2026-12-21; upstream moved to 7b57c7d on 2026-12-25)
Upstream https://github.com/deegolol/echo commit `7b57c7d4aa9463981968cca895da0ef5b35f9e6d` (Echo 1.0.5, brain 0.3.0), MIT (Copyright (c) 2026 Freefall contributors; Copyright (c) 2026 deegolol and Echo contributors). `freefall-lines`, `freefall-pycompat`, `freefall-client-core`, and `freefall-protocol` are git dependencies pinned to that commit. Phase 3 reuses the core client's OS-neutral session, safety, owner-proof, and fake-backend code; no Echo Python code or runtime is included. `freefall-gate` is vendored in `third_party/echo-gate` with its updated LICENSE; upstream now ships `src/agent.rs` at this commit, so every vendored source file matches upstream (only the workspace fields in `Cargo.toml` and the fixture path override in `tests/parity.rs` differ). It passes upstream's full parity suite (11 MB fixture, kept out of Git; set `ECHO_GATE_FIXTURE`, and CI fetches that file from the pinned revision). The phase-2 planner prompt in `apps/desktop-agent/src/prompt.rs` is ported from upstream file `src/freefall/brain/prompt.py` (unchanged between the two revisions; the default Windows template and its shortcuts/drawing sections); its MIT notice is retained in `apps/desktop-agent/ECHO-LICENSE` and `third_party/echo-gate/LICENSE`. License notes for this revision: Echo's LICENSE now also credits deegolol and Echo contributors; Echo Vision 1 remains Apache-2.0 (base MiniCPM-o 4.5, Apache-2.0); Echo 1.0.5 adds an optional experimental local planner model, Qwen4-35B-A3B (Apache-2.0, from Hugging Face only if picked), which our port neither downloads nor uses; upstream ships `licenses/Apache-2.0.txt` for those Apache-2.0 parts. Echo states zero vendored GPL. The bump adds no new registry packages to our locks. Other direct deps: `serde` 1.0.230 and `serde_json` 1.0.157 (MIT OR Apache-2.0), `getrandom` 0.3.4 (MIT OR Apache-2.0), `regex` 1.13.2 and `fancy-regex` 0.20.2 (MIT OR Apache-2.0 / MIT). The small blocking HTTP client is `ureq` **2.12.1**, **MIT OR Apache-2.0**, https://github.com/algesten/ureq, pinned exactly in `Cargo.toml`; default features are disabled and only `json` and `tls` are enabled. Its Rustls backend is `rustls` **0.23.49**, **Apache-2.0 OR ISC OR MIT**, https://github.com/rustls/rustls; the resolved crypto provider is `ring` **0.17.14**, **Apache-2.0 AND ISC**, https://github.com/briansmith/ring. The resolved root stores are `webpki-roots` **0.26.11** and **1.0.12** (**CDLA-Permissive-2.0**), with `rustls-webpki` **0.103.17** (**ISC**) and `url` **2.5.9** (**MIT OR Apache-2.0**). No native-tls/OpenSSL backend is used. `Cargo.lock` records the complete resolved tree and checksums; this is a dependency metadata and provenance inventory, not a new legal approval. No GPL. Reason: port Echo's Python brain to Rust so it runs with no Python runtime; plan in [docs/desktop-agent/PLAN.md](desktop-agent/PLAN.md).

Phase 3 also uses `tungstenite` **0.30.0** (**MIT OR Apache-2.0**, https://github.com/snapview/tungstenite-rs), with default features disabled and only `handshake`, for the loopback Echo WebSocket; `data-encoding` **2.11.1** (**MIT**, https://github.com/ia0/data-encoding) for optional OpenAI JPEG data URLs; and the first-party `settings` crate (**MIT**) for the default-off `echo.drive_enabled` choice. The resolved `getrandom` 0.4.4 and other transitive packages are recorded with checksums in `apps/desktop-agent/Cargo.lock`. LFM 3 1.7B is text-only, so screenshot upload is disabled by default and is only enabled for a planner that accepts image content. No model, binary, screenshot, or credential is stored in Git.

Phases 4 and 5 add no new third-party runtime. `apps/desktop-agent/src/vision.rs` is a small Rust implementation of the UIA-first/provider-grounder order and one-line grounding prompt from upstream file `src/freefall/live/resolve.py` at the same pinned commit; it is not the upstream fuzzy resolver, cache, crop, or early-start machinery. Echo's MIT notice above and in `apps/desktop-agent/ECHO-LICENSE` applies. The vision client reuses the recorded `ureq` and `data-encoding` versions and is loopback-only. `apps/jarvis-host` uses the first-party Desktop Agent, JARVIS Core, pill, Settings, and Voice crates; its direct `serde_json` **1.0.157** (**MIT OR Apache-2.0**) and dev-only `freefall-client-core` were already recorded above. `apps/jarvis-host/Cargo.lock` records its complete resolved graph. No model, binary, screenshot, audio recording, or credential is stored in Git.

Phase 6 adds no dependency or runtime. `apps/desktop-agent/src/instant.rs`, `speed.rs`, and `uia.rs` are small Rust implementations informed by upstream `src/freefall/instant.py`, `src/freefall/live/workflows.py`, and `src/freefall/server/routines.py` at the same pinned MIT commit; they do not copy the upstream Python implementation, parameterization, fuzzy matching, or early-start machinery. The exact instant table, five-action replay loop, three-second revalidating UIA cache, local macro/history JSON schema, and Workspaces `macro:` hook are LyfeOS changes. Echo's MIT notice above and in `apps/desktop-agent/ECHO-LICENSE` applies. Screen fingerprints and history/macro files stay in the per-user Jarvis `echo` folder (`%APPDATA%\Jarvis\echo` on Windows); no model, binary, screenshot, or credential is stored in Git.

## Echo on Linux (2026-12-31)

`echo/apps/desktop-agent/src/linux` gives Echo its eyes, mouse and keys on Linux. Open-source projects like OpenAI's Skydive that run on Linux were read first:

| Project | Commit | Licence | Decision |
| --- | --- | --- | --- |
| [deegolol/echo](https://github.com/deegolol/echo) | `7b57c7d4aa9463981968cca895da0ef5b35f9e6d` | MIT | Used. Its own `freefall-linux` 0.3.0 is a pinned Git dependency: X11 pictures, mouse, keys, and "the person took the mouse". Its safety rules stay in front of every action. Notice: `echo/ECHO-LICENSE`. |
| [omerdeb/skydive-linux](https://github.com/omerdeb/skydive-linux) | `7a87defcdddc06da2350c4d46c9427b9abeb6c39` | Apache-2.0, with a NOTICE | A small part of its way into KDE on Wayland was adapted (`kwin.js`, `kwin.rs`), because Echo has none. Marked in both files; notice and licence text in `echo/ECHO-LICENSE`. |
| [graseeel/Versailles](https://github.com/graseeel/Versailles) | through skydive-linux | Apache-2.0, Copyright 2026 The Versailles Authors | skydive-linux's script started from it. Same notice. |
| [agent-sh/computer-use-linux](https://github.com/agent-sh/computer-use-linux) | `d5dc7b41ab349eecef521a4f141b8217d1c73847` | MIT | Read only. A tool server for other agents, with no safety gate or voice. |
| [lymvista/DeskDive](https://github.com/lymvista/DeskDive) | `68349a83f7df0d822dd96dd9ac20d9a7d2ed553c` | MIT OR Apache-2.0 | Read only. Would replace JARVIS instead of joining it. |
| [colonelpanic8/freefall](https://github.com/colonelpanic8/freefall) | `59fddf69cab75d13418d34fae347e0b5cc537115` | MIT | Read only. An older branch of the project Echo is built on. |
| [GeekLuffy/ZeroDrag](https://github.com/GeekLuffy/ZeroDrag) | `ba489ee9de1df9498fdb720752c46b572a212cec` | MIT | Read only, no code taken. |

New direct packages, Linux only: `zbus` 5.13.2 (MIT, https://github.com/dbus2/zbus) for the names on the screen and for KWin, `x11rb` 0.13.2 (MIT OR Apache-2.0, https://github.com/psychon/x11rb), and `wayland-client` 0.31, `wayland-backend` 0.3 and `wayland-scanner` 0.31 (MIT, https://github.com/Smithay/wayland-rs). `echo/apps/desktop-agent/Cargo.lock` lists the rest. `fake-input.xml` holds only the names, numbers and types of KDE's `fake_input` protocol, written for this project. AT-SPI, KWin and the X server are the desktop's own, spoken to from outside. No GPL code is linked.

## apps/notifications (first-party crate, 2026-12-20; local thumbnail/options update 2026-12-21)
First-party notification core; no upstream code copied, nothing forked. Windows APIs used are documented OS APIs (Windows.UI.Notifications toasts, `SHQueryUserNotificationState`), called through `windows` 0.101.0 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs), Windows only. Other direct dependencies: `serde` 1.0.230 and `serde_json` 1.0.157 (MIT OR Apache-2.0, https://github.com/serde-rs) for the history log; in-repo `settings`, `resource-engine`, and `screenshot-config` through Settings. Full locked list: [apps/notifications/DEPENDENCIES.md](../apps/notifications/DEPENDENCIES.md). No GPL, LGPL or AGPL. Rationale: a small shared library is lighter than adopting a notification framework, and keeps the "never approve from a notification" rule in one place.

## apps/daily-core, apps/calculator, apps/clock, apps/notes, and apps/calendar (first-party crates, 2026-12-21)
Clean-room offline calculator/conversions, persistent clock and world clocks, plain-file calendar/ICS, and Markdown sticky notes, now split into four apps over one headless core; no upstream application code or assets copied. Core direct dependencies remain `rust_decimal` 1.43.0 (MIT, https://github.com/paupino/rust-decimal), `chrono` 0.4.46 and `chrono-tz` 0.10.4 (MIT OR Apache-2.0, https://github.com/chronotope/chrono and https://github.com/chronotope/chrono-tz), `iana-time-zone` 0.1.65 (MIT OR Apache-2.0, https://github.com/strawlab/iana-time-zone), and `serde` 1.0.230 / `serde_json` 1.0.157 (MIT OR Apache-2.0, https://github.com/serde-rs). Notifications reuse retains Windows-only `windows` 0.101.0 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs). Notepad and its `regex` 1.13.2 graph remain dev-only in the default core graph for vault compatibility; Notes alone enables the optional `notepad-inbox` feature for its normal Inbox handoff.

The opt-in `design-tokens/win32` helper and four thin shells add no new third-party package family: they reuse exact `windows-sys` 0.61.2 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs, source revision `32c3144490c016fe496a0aed769bce60987a2e9d`) for documented Win32/GDI/DPI/registry APIs. Icons are original geometric images generated in memory; no icon or binary asset is committed. Complete activated target-all/build/dev graphs, distinct inactive lock entries, exact versions/source revisions, licenses, target scopes, first-party paths, and reproduction commands are in [daily-core](../apps/daily-core/SBOM.md), [Calculator](../apps/calculator/SBOM.md), [Clock](../apps/clock/SBOM.md), [Notes](../apps/notes/SBOM.md), [Calendar](../apps/calendar/SBOM.md), and the updated [Launcher](../apps/launcher/SBOM.md) inventories. No GPL/LGPL/AGPL/SSPL-only package appears in an activated graph; inactive `r-efi` entries also offer MIT/Apache-2.0 alternatives. No advisory-scan pass is claimed because cargo-deny/cargo-audit were unavailable. Rationale: with no selected UI framework, a tested shared core and thin solid-surface Win32 shells avoid a new UI/runtime supply chain while reusing Notifications and Notepad formats.

The Daily follow-ups add no new third-party package family. Calculator's programmer/mini/copy modes reuse the recorded `windows-sys` 0.61.2 clipboard APIs; Clock's Focus preset and weekday repeats add no dependency; Calendar directly reuses exact `chrono` 0.4.46 and `chrono-tz` 0.10.4 for its grid. Notes' opt-in Inbox handoff activates first-party `notepad` 0.1.0 and `syntax-highlight` 0.1.0 plus `aho-corasick` 1.1.5 (Unlicense OR MIT, https://github.com/BurntSushi/aho-corasick, revision `5178060ce73d91938f8582d0360e3be031380440`) and `regex` 1.13.2 / `regex-automata` 0.4.19 / `regex-syntax` 0.8.12 (MIT OR Apache-2.0, https://github.com/rust-lang/regex, revision `4226f214c56e584304520adb9080bcc4c792390e`). These packages were already recorded for Notepad/Screenshot; Calculator, Clock, Calendar, and Launcher do not activate them. Exact target scopes and inactive entries remain in the SBOM links above.

## apps/screenshot and crates/screenshot-config (first-party, 2026-12-21; history/OCR/annotation/vault follow-ups)
Clean-room Screenshot implementation; no upstream application code, icons, models, language packs, or media copied. Direct third-party dependencies are `png` 0.18.1 (MIT OR Apache-2.0, https://github.com/image-rs/image-png) for lazy PNG encoding/decoding and memory-only history thumbnails, `font8x8` 0.3.1 (MIT code and public-domain 8×8 font data, https://gitlab.com/saibatizoku/font8x8-rs) for minimal annotation text, Windows-only `windows-sys` 0.61.2 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs) for documented GDI, per-monitor DPI, `RegisterHotKey`, layered-window, and clipboard APIs, and Windows-only `windows` 0.101.0 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs) for local `Windows.Media.Ocr.OcrEngine`, `SoftwareBitmap`, and cryptographic-buffer interop. Notifications also uses `windows` 0.101.0 for local toast delivery. OCR uses recognizer languages already installed in the Windows user profile; Screenshot downloads no model or language pack and introduces no Python, cloud, network, or native OCR dependency. This avoided adding a separate OCR crate and its model/licensing supply chain. The annotation/Notepad-vault follow-up adds first-party `notepad` 0.1.0 and `syntax-highlight` 0.1.0 path dependencies to reuse the create-new attachment writer rather than duplicate vault logic. Its newly activated external graph is `regex` 1.13.2, `regex-automata` 0.4.19, and `regex-syntax` 0.8.12 (MIT OR Apache-2.0, https://github.com/rust-lang/regex), plus `aho-corasick` 1.1.5 (Unlicense OR MIT, https://github.com/BurntSushi/aho-corasick); Notepad's existing SBOM records the same packages. Every resolved package, exact version, license, upstream URL, target, and rationale is recorded in [apps/screenshot/SBOM.md](../apps/screenshot/SBOM.md); `Cargo.lock` pins checksums. No GPL/LGPL/AGPL/SSPL package appears in either resolved graph. Build independently rather than fork because the required interaction is a small DIB-first, no-focus capture flow and the repository has no approved UI framework; the headless core stays behind traits with a thin Win32 front-end. Microsoft API references and evidence limits are in [docs/screenshot/DESIGN.md](screenshot/DESIGN.md).

## apps/media (first-party crate, 2026-12-21)
Clean-room local image/audio/video viewer with playlists, an opt-in tagged music library, non-destructive PNG quick edit/Sketch handoff, SRT/VTT subtitles, and per-user playback settings; no upstream application code, icons, codecs, media, or worker process copied. Direct dependencies: `image` =0.25.9 (MIT OR Apache-2.0, https://github.com/image-rs/image) with default features disabled and only BMP/GIF/JPEG/PNG/WebP enabled; `kamadak-exif` =0.6.1 (BSD-2-Clause, https://github.com/kamadak/exif-rs); `lofty` =0.24.0 (MIT OR Apache-2.0, https://github.com/Serial-ATA/lofty-rs) with default features disabled for pure-Rust title/artist/album tags and on-demand cover art; `serde` =1.0.230 with derive and `serde_json` =1.0.157 (MIT OR Apache-2.0, https://github.com/serde-rs/serde and https://github.com/serde-rs/json) for versioned resume/settings data; Windows-only `windows` and `windows-core` =0.101.0 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs) for documented Win32/GDI/clipboard/COM/Media Foundation/SMTC APIs; and the in-repo `design-tokens` path crate. Media Foundation uses installed Windows codecs and a canonical local byte stream with `MFSTARTUP_NOSOCKET`; no ffmpeg/mpv worker or bundled codec is present. SMTC is primary for Windows media keys/system overlay; all-or-nothing `RegisterHotKey` is only a fallback after SMTC setup fails and is never a low-level hook. AVIF is not enabled: optional `image` routes need separate native/MPL/BSD review, `zenavif` is AGPL/commercial, and other candidates did not receive a completed pinned provenance/conformance audit. Every resolved package, exact version, declared licence, upstream URL, target, and rationale is recorded in [apps/media/SBOM.md](../apps/media/SBOM.md); `Cargo.lock` pins checksums. No GPL/LGPL/AGPL/SSPL expression appears in the locked metadata. PR 24 selected no UI framework, so the front-end is thin Win32 with a headless tested core and shared `UiTheme`/shiori rows. Forty-three Linux tests and Linux/MSVC strict Clippy plus MSVC cross-checks pass; nothing ran on Windows. `cargo-deny` and `cargo-audit` are unavailable, so no advisory scan is claimed.

## crates/syntax-highlight and terminal colour schemes (first-party, 2026-12-20)
First-party lexers for Rust, JSON, TOML, shell, PowerShell and Markdown; no upstream code or grammar copied, nothing forked. Runtime rendering uses the in-repo `design-tokens` crate (`serde_json` 1, MIT OR Apache-2.0). An optional, default-off `serde` feature (MIT OR Apache-2.0) derives serialization for the existing `Language`, `Scope`, and `Span` types; Preview enables it for protocol-v3 worker spans without changing other consumers' defaults. Considered and not used: `syntect` (MIT, bundles Sublime grammars and onig/fancy-regex), `tree-sitter` (MIT, needs a C toolchain and per-language grammars), `inkjet` (MIT/Apache, tree-sitter based); a viewer needs lexical colouring only. The Terminal colour-scheme output follows the documented Windows Terminal JSON fragment format (https://learn.microsoft.com/en-us/windows/terminal/json-fragment-extensions), WezTerm colour-scheme TOML and Alacritty TOML; no code from those projects. No GPL, LGPL or AGPL.

## JARVIS prototype inventory

The clean-room JARVIS prototype imports no upstream application, inference, ASR or TTS code/assets. Its locked Rust dependency license metadata and provenance limits are recorded in [apps/jarvis/THIRD_PARTY.md](../apps/jarvis/THIRD_PARTY.md). That inventory is not a completed legal audit or generated SBOM; distribution requires notice and license review.

## App audits
- [Preview design](preview/DESIGN.md) and [dependency audit](../apps/preview/DEPENDENCIES.md): clean-room bounded document/image parsers, isolated workers, hayro 0.10.0 PDF page rendering, worker-side highlighting through the first-party `syntax-highlight` and `design-tokens` crates, explicit per-user Open in handoffs, and an optional eframe/egui 0.35 UI. Registry versions and checksums are pinned in `apps/preview/Cargo.lock`. MPL-2.0 obligations for `resvg`/`usvg`, hayro notices, UI font licenses, and the target-specific `self_cell` Apache-2.0 license-branch choice are recorded. PR #18 design-token provenance is in `apps/preview/UI_TOKENS.md`; shared syntax-color provenance is in the syntax-highlight section above.

## Resource-engine CI actions

Manifests were reviewed at the recorded commits. This is a CI dependency and manifest review, not a claim of a line-by-line security audit. Both actions are CI-only integrations; no action source is vendored or redistributed, no fork is made, and no product performance claim is based on them. MIT license and notice obligations remain with any redistribution of the upstream action source.

| Action | Exact source and revision | License | Dependencies and security scope | Integration rationale |
|---|---|---|---|---|
| Checkout | https://github.com/actions/checkout commit `11d5960a326750d5838078e36cf38b85af677262` (`v4.4.0`, also `v4`) | MIT | Uses the GitHub runner and git. Workflow grants `contents: read` and sets `persist-credentials: false`; no SSH key or extra token is configured. | Checkout only the repository needed by the two CI jobs. |
| Rust toolchain | https://github.com/dtolnay/rust-toolchain commit `e3de266d830a87de7ef0d2a8fd0427848d6e58f1` (`stable` branch at review) | MIT | Composite action invokes rustup and official Rust distribution endpoints. Rust is pinned to `1.100.1`; only the requested components/target are installed. Review covers the manifest and download path, not the entire rustup toolchain. | Reproducible Linux formatting/lint/tests and an MSVC target compile-check without adding a crate dependency. |

The crate's `Cargo.lock` contains only `resource-engine`; its third-party package SBOM is therefore empty. CI action versions are recorded here rather than tracked as floating tags in the workflow.

## Resource-engine-bench provenance and license review

The policy core is first-party code. On `vibe/main` the bench depends on the canonical `apps/resource-engine` crate (PR #29) by path; PR #31's identical vendored snapshot of commit `397c18bbd0ebf69e781a47e74d7462b5688676e0` was removed there. See `apps/resource-engine-bench/VENDORED-CORE.md`. It is not an external dependency and no new license is asserted for it or the bench crate. Both crates use `publish = false`; repository licensing remains an owner decision.

`Cargo.lock` is the exact package SBOM. The table below was generated from `cargo metadata --locked --format-version 1`. License fields and direct manifests were reviewed, not every line of transitive source. No copyleft license was present in the locked metadata. MIT, Apache-2.0, Unlicense, and Unicode-3.0 terms are permissive for this use. Upstream licenses and notices must be retained when redistributing the corresponding packages. Cargo downloads those packages and their notices rather than this repository vendoring them.

| Package | Locked version | Declared license | Upstream |
|---|---|---|---|
| itoa | 1.0.19 | MIT OR Apache-2.0 | https://github.com/dtolnay/itoa |
| memchr | 2.8.4 | Unlicense OR MIT | https://github.com/BurntSushi/memchr |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | https://github.com/dtolnay/proc-macro2 |
| quote | 1.0.47 | MIT OR Apache-2.0 | https://github.com/dtolnay/quote |
| serde | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs/json |
| syn | 2.0.119 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn |
| syn | 3.0.10 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | https://github.com/dtolnay/unicode-ident |
| windows | 0.61.3 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-collections | 0.2.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-core | 0.61.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-future | 0.2.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-link | 0.1.3 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-numerics | 0.2.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-result | 0.3.4 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-strings | 0.4.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-threading | 0.1.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| zmij | 1.0.23 | MIT | https://github.com/dtolnay/zmij |

Direct dependencies were selected for JSON serialization and supported Windows APIs. Transitive packages are build/runtime implementation details recorded here for provenance; no performance or security claim is inferred from license metadata. `windows` is used only for the Windows target. `serde` and `serde_json` are used on all targets for JSONL and summaries.

## Resource-engine-JARVIS adapter provenance and license review

The adapter is first-party code and imports no upstream application or inference runtime. Its normal dependencies are the canonical first-party `jarvis-core`, `resource-engine`, and `resource-engine-bench` path crates; `serde_json` 1.0.157 is a dev-only dependency for JSONL round-trip tests. It reuses the bench's supported Windows sensor implementation rather than adding another DXGI binding.

`apps/resource-engine-jarvis/Cargo.lock` is the exact package SBOM. Its resolved third-party packages and versions are the union of the JARVIS and bench inventories above: `itoa`, `memchr`, `proc-macro2`, `quote`, `serde`, `serde_core`, `serde_derive`, `serde_json`, `syn` 2.0.119/3.0.10, `unicode-ident`, `zmij`, and the listed `windows` 0.61.3 family. No additional package family or copyleft license is introduced by the locked metadata. This is a manifest/license-metadata review, not a complete source security or legal audit; upstream notices remain required on redistribution.

The external `llama-server` and GGUF remain user-supplied and are neither linked nor modified by this crate. The worker exporter does not inject into another process. Actual worker VRAM remains unmeasured until the intended worker explicitly hosts the export and its process identity is verified.

## Resource-engine-bench CI actions

Manifests were reviewed at the recorded commits. This is a CI dependency and manifest review, not a claim of a line-by-line security audit. Both actions are CI-only integrations; no action source is vendored or redistributed, no fork is made, and no product performance claim is based on them. MIT license and notice obligations remain with any redistribution of the upstream action source.

| Action | Exact source and revision | License | Dependencies and security scope | Integration rationale |
|---|---|---|---|---|
| Checkout | https://github.com/actions/checkout commit `11d5960a326750d5838078e36cf38b85af677262` (`v4.4.0`, also `v4`) | MIT | Uses the GitHub runner and git. Workflow grants `contents: read` and sets `persist-credentials: false`; no SSH key or extra token is configured. | Checkout only the repository needed by the CI jobs. |
| Rust toolchain | https://github.com/dtolnay/rust-toolchain commit `e3de266d830a87de7ef0d2a8fd0427848d6e58f1` (`stable` branch at review) | MIT | Composite action invokes rustup and official Rust distribution endpoints. Rust is pinned to `1.100.1`; only requested components/targets are installed. Review covers the manifest and download path, not the entire rustup toolchain. | Reproducible Linux fixture/core tests, formatting, lint, and MSVC compile-checks. |

## Automation prototype direct dependencies

Package metadata and `.cargo_vcs_info.json` were inspected from the exact crates used by the build. Existing direct dependencies use `MIT OR Apache-2.0`; `ed25519-dalek 2.2.0` uses `BSD-3-Clause`. Distributions must retain the applicable copyright and license notices. Exact direct versions are pinned in `apps/automation/Cargo.toml`, and all transitive versions and checksums are recorded in `apps/automation/Cargo.lock` as the prototype SBOM. No upstream source was copied into this repository and no binaries are committed.

| Crate | Exact source revision | Use and audit notes |
|---|---|---|
| `serde 1.0.230` | [serde-rs/serde `0233d417233589e5429d6235cacdb93d738d543a`](https://github.com/serde-rs/serde/tree/0233d417233589e5429d6235cacdb93d738d543a/serde) | Typed worker/plan serialization. Derive macros are build-time only. Package includes MIT and Apache license texts. |
| `serde_json 1.0.157` | [serde-rs/json `fb0e0849a5f39efdf2847519d762fd130ec9f290`](https://github.com/serde-rs/json/tree/fb0e0849a5f39efdf2847519d762fd130ec9f290) | Local stdin/stdout worker JSON and canonical permission encoding. Messages are capped at 64 KiB; no network use. Package includes MIT and Apache license texts. |
| `sha2 0.10.9` | [RustCrypto/hashes `82c36a428f8d6f05f3bfccdedb243e9d1f85359d`](https://github.com/RustCrypto/hashes/tree/82c36a428f8d6f05f3bfccdedb243e9d1f85359d/sha2) | SHA-256 identity receipts, backup previews, and read-only undo verification. Package includes MIT and Apache license texts. |
| `ed25519-dalek 2.2.0` | [dalek-cryptography/curve25519-dalek `8016d6d9b9cdbaa681f24147e0b9377cc8cef934`](https://github.com/dalek-cryptography/curve25519-dalek/tree/8016d6d9b9cdbaa681f24147e0b9377cc8cef934/ed25519-dalek) | Optional recipe signing and strict verification; Rust 1.81 minimum. Uses only `std` and `zeroize`; default features and the `fast` precomputed-table path are disabled. [BSD-3-Clause license](https://github.com/dalek-cryptography/curve25519-dalek/blob/8016d6d9b9cdbaa681f24147e0b9377cc8cef934/ed25519-dalek/LICENSE); retain its copyright, conditions, and disclaimer. This is not MIT/Apache-2.0. |
| `libc 0.2.161` | [rust-lang/libc `63b4a641b774f451d4faa2e1b8d3ec0fe7e03c44`](https://github.com/rust-lang/libc/tree/63b4a641b774f451d4faa2e1b8d3ec0fe7e03c44) | Linux only; used for `kill(-pgid, SIGKILL)` and `ESRCH`. Package includes MIT and Apache license texts. |
| `windows-sys 0.59.0` | [microsoft/windows-rs `308e08ec259027ebbef11b8ef838923626bf821e`](https://github.com/microsoft/windows-rs/tree/308e08ec259027ebbef11b8ef838923626bf821e/crates/libs/sys) | Windows only; Job Object, process, and `ShellExecuteW` declarations. No Windows binary is redistributed by this repository. License expression verified from package metadata; retain upstream notices in distributions. |
| `static_assertions 1.1.0` | [nvzqz/static-assertions-rs `18bc65a094d890fe1faa5d3ccb70f12b89eabf56`](https://github.com/nvzqz/static-assertions-rs/tree/18bc65a094d890fe1faa5d3ccb70f12b89eabf56) | Development only; proves the JARVIS adapter lacks execution, approval, and reset traits. Package includes MIT and Apache license texts. |

This is a prototype dependency inventory, not a distribution approval or a claim of independent security, maintenance, or performance benchmarking. Transitive crates still require license/security review before packaging. No performance claims are made.

## Referenced LyfeOS crates on `vibe/main`

These were read-only design references at commit [`e7243f01a22d0dc608c343fc3d1405d92f114547`](https://github.com/heylyfe/LyfeOS/tree/e7243f01a22d0dc608c343fc3d1405d92f114547). That branch was not merged, checked out, or copied into this PR. Automation has no path dependency on any of these crates.

| Reference | Version and upstream URL | Licence status and use limit |
|---|---|---|
| `updater-core`, `apps/updater/src/manifest.rs` | 0.1.0; [source at the reference commit](https://github.com/heylyfe/LyfeOS/tree/e7243f01a22d0dc608c343fc3d1405d92f114547/apps/updater) | No licence metadata or Updater licence file was present in the referenced snapshot. No code was copied or redistributed; only the general canonical-JSON/`verify_strict` design pattern was reused. All rights remain with their owners. |
| `settings`, `apps/settings/src/schema.rs` | 0.1.0; [source](https://github.com/heylyfe/LyfeOS/tree/e7243f01a22d0dc608c343fc3d1405d92f114547/apps/settings) and [MIT licence](https://github.com/heylyfe/LyfeOS/blob/e7243f01a22d0dc608c343fc3d1405d92f114547/apps/settings/LICENSE), copyright LyfeOS contributors | Informed the typed settings-menu fields and validated default-off model. No code or direct dependency was taken; any future copied code or distribution must retain the MIT notice. |
| `resource-engine`, `apps/resource-engine/src/sensor.rs` and `policy.rs` | 0.1.0; [source at the reference commit](https://github.com/heylyfe/LyfeOS/tree/e7243f01a22d0dc608c343fc3d1405d92f114547/apps/resource-engine) | No licence metadata or licence file was present in the referenced snapshot. No code was copied; only the trait/adapter boundary was used as a design reference. Its documentation disclaims physical Windows sensor, game, and anti-cheat validation. |
| `resource-engine-jarvis`, `apps/resource-engine-jarvis/src/adapter.rs` | 0.1.0; [source at the reference commit](https://github.com/heylyfe/LyfeOS/tree/e7243f01a22d0dc608c343fc3d1405d92f114547/apps/resource-engine-jarvis) | No licence metadata or licence file was present in the referenced snapshot. No code was copied; the reference reinforces keeping JARVIS behind a narrower adapter rather than granting host powers. |

Unclear licence status is a blocker for copying or distributing those reference crates, not a claim that their ideas cannot be discussed. The new Automation types and tests were written independently for this PR.

## Automation CI action

| Action | Exact source revision | Use and licence |
|---|---|---|
| `actions/checkout` | [`11bd71901bbe5b1630ceea73d27597364c9af683` (v4.2.2)](https://github.com/actions/checkout/tree/11bd71901bbe5b1630ceea73d27597364c9af683) | Reads the pull-request branch for Linux and Windows jobs. [MIT License](https://github.com/actions/checkout/blob/11bd71901bbe5b1630ceea73d27597364c9af683/LICENSE), copyright GitHub, Inc. and contributors; retain the notice in redistributions. |

## apps/launcher (first-party)

Clean-room optional Win32 launcher; no upstream launcher code, icons, or assets copied and nothing forked. It integrates through the in-repo `lyfe-search` public API behind `SearchProvider`, `setup-launcher`'s public `resolve`, Daily's read-only today API behind `TodayProvider`, Daily's calculator/clock/notes API, JARVIS Core's typed turn and confirmation API, and Notifications-core's existing Daily delivery boundary. Search is a Windows-only path dependency because its existing storage-feed code uses Windows file sharing; Launcher does not edit Search, Explorer, Storage, or Daily. The quick-action edges (PR #95) add `jarvis-core` and `notifications-core` and activate the existing `rust_decimal` 1.43.0 graph. Daily is a normal dependency (quick actions); the default `daily-adapter` feature only adds the today results. Daily's exact pinned graph is documented above. Direct third-party dependencies remain `serde` 1.0.230 and `serde_json` 1.0.157 (MIT OR Apache-2.0), Windows-only `windows-sys` 0.61.2 (MIT OR Apache-2.0), and dev-only `tempfile` 3.27.0 (MIT OR Apache-2.0). Exact source revisions are serde `0233d417233589e5429d6235cacdb93d738d543a`, serde_json `fb0e0849a5f39efdf2847519d762fd130ec9f290`, windows-sys `32c3144490c016fe496a0aed769bce60987a2e9d`, and tempfile `5c8fa12eb584931b4f1bccfde87eb72fbfa7dc61`; `setup-launcher` also brings the existing `windows` 0.101.0 family at upstream revision `ac9f713f12ba61f08ad93636c7b5d602988b8320`. Versions and registry checksums are pinned in `apps/launcher/Cargo.lock`. The complete activated target-all/build/dev graph, distinct inactive lock entries, exact revisions, licenses, upstream URLs, target scopes, and first-party undeclared-license limits are in [apps/launcher/SBOM.md](../apps/launcher/SBOM.md). No GPL/LGPL/AGPL-only package appears in the filtered Linux or Windows runtime graphs. Dev-only/inactive `r-efi` entries offer MIT or Apache-2.0 alternatives to their LGPL option. This is a manifest/license-metadata review, not a source-security audit or redistribution approval; upstream notices and first-party license review remain required before release.

## apps/automation/app and apps/automation/macros

Our own window, recorder and macro file; nothing forked, and no code, icons or file format taken from another macro tool. No library that the repository did not have already: `serde`, `serde_json`, `windows` and `windows-sys` (all MIT OR Apache-2.0), used as unmodified libraries. The full list is in [apps/automation/app/SBOM.md](../apps/automation/app/SBOM.md).

## apps/review (first-party crate, 2026-12-22)
First-party; no upstream code copied. Idea reference: Tern, https://github.com/stencil-hq/tern commit `5469cf783ef37901c43b1e089309afcd369fa484`, MIT (nothing copied, no notice owed). It starts the user's own Git for Windows (GPL-2.0, https://gitforwindows.org) as a separate program and does not ship it. Direct dependencies: `serde` 1.0.230, `serde_json` 1.0.157, `windows-sys` 0.61.2 and, for tests, `tempfile` 3.27.0, all MIT OR Apache-2.0. Full list: [apps/review/SBOM.md](../apps/review/SBOM.md).

## apps/mail

Our own window and mail code; nothing forked, and no code, icons or assets taken from another mail client. Integrated as unmodified libraries because they do the parts that are easy to get wrong:

| Package | Upstream | Licence | Why |
|---|---|---|---|
| `imap` 3.0.0-alpha.15 | https://github.com/jonhoo/rust-imap | Apache-2.0 OR MIT | Talks to the mail servers without an async runtime |
| `mail-parser` 0.11.9 | https://github.com/stalwartlabs/mail-parser | Apache-2.0 OR MIT | Reads letters in every old format and alphabet |
| `native-tls` 0.2.18 | https://github.com/sfackler/rust-native-tls | MIT OR Apache-2.0 | Encryption by Windows itself (Schannel), so Windows Update keeps it safe |
| `chrono` 0.4.46 | https://github.com/chronotope/chrono | MIT OR Apache-2.0 | Local dates |
| `lettre` 0.11.26 | https://github.com/lettre/lettre | MIT | Builds a letter and hands it to the sending server |
| `ureq` 3.6.0 | https://github.com/algesten/ureq | MIT OR Apache-2.0 | HTTPS to Microsoft, without an async runtime |
| `sha2` 0.10.9 | https://github.com/RustCrypto/hashes | MIT OR Apache-2.0 | The proof (PKCE) in Microsoft's sign-in |
| `getrandom` 0.4.4 | https://github.com/rust-random/getrandom | MIT OR Apache-2.0 | Random numbers from Windows for that proof |
| `base64` 0.22.1 | https://github.com/marshallpierce/rust-base64 | MIT OR Apache-2.0 | Encoding for Microsoft's service |
| `url` 2.5.9 | https://github.com/servo/rust-url | MIT OR Apache-2.0 | Reads and builds addresses safely |
| `imap-proto` 0.16.7 | https://github.com/djc/tokio-imap | MIT OR Apache-2.0 | The types behind `imap`, to find the Sent folder |

`url` brings the ICU4X tables under Unicode-3.0. Keep the MIT, Apache and Unicode notices when distributing. The full list is in [apps/mail/SBOM.md](../apps/mail/SBOM.md).

## apps/weather

Our own window, pictures and code; nothing forked. No new package: `serde`, `serde_json` and `windows-sys` were already in use, and the connection is Windows' own WinHTTP. It uses two services, checked 2026-12-22:

| Service | Terms | Licence of the data | What we do for it |
|---|---|---|---|
| Open-Meteo forecast API | https://open-meteo.com/en/terms (free for non-commercial use, under 10,000 questions a day, no key) | [CC BY 4.0](https://open-meteo.com/en/licence) | "Weather data by Open-Meteo.com" and a licence link, always in the window |
| Open-Meteo geocoding API, with GeoNames data | https://open-meteo.com/en/docs/geocoding-api | [CC BY 4.0](https://www.geonames.org/) | "Cities by GeoNames" link, always in the window |

Open-Meteo's server is AGPL-3.0. We only ask it questions over the internet; none of its code is here. If LyfeOS is ever sold or carries advertising, this app needs Open-Meteo's paid plan or another source. The full package list is in [apps/weather/SBOM.md](../apps/weather/SBOM.md).

## apps/widgets

Our own code and drawings; the idea of widgets on the desktop is Rainmeter's (https://www.rainmeter.net/, GPL-2.0-or-later). Its source was not read, and no code, skin or art was copied. No new package. It asks Open-Meteo through Weather's own code, under the terms above, and shows "Weather data by Open-Meteo.com" with links in its menu. The full package list is in [apps/widgets/SBOM.md](../apps/widgets/SBOM.md).

## apps/game-library

Our own code and drawings; nothing forked and no new package. Where each launcher writes down its games is a fact that other projects found first. Read on 2026-12-23, and no code was copied:

| Project | Licence | What we learned |
|---|---|---|
| [game-scanner](https://github.com/EqualGames/game-scanner) 1.1.4 | MIT, Copyright (c) 2020 Matheus Albino | Where the launchers keep their lists |
| [GameFinder](https://github.com/erri120/GameFinder) | GPL-3.0 | The same, for Xbox and EA. Facts only; none of its code is here |
| [PlayniteExtensions](https://github.com/JosefNemec/PlayniteExtensions) | MIT, Copyright (c) 2020 Josef Nemec | Battle.net's short names for its games |
| [Steam-Dock-Extension, issue 1](https://github.com/ScymicX/Steam-Dock-Extension/issues/1) | No code read | The names of Steam's cover files |
| [BetelgeuseOS](https://github.com/ssa9er/BetelgeuseOS) | Its own parts are not open source | The idea of a game centre, from one screenshot |

Covers belong to their makers. Game Library shows the files that the launchers already keep on this PC, and downloads the missing ones for this user from Steam, GOG, Epic, the Microsoft Store and Twitch's picture server. These answers need no key, but they are not all documented for others to use, and may stop or change; then the covers are drawn. None is in Git or in a pack. If LyfeOS is ever sold, check each shop's terms first. Launcher names are only used to say where a game comes from; no logo is copied. The full package list is in [apps/game-library/SBOM.md](../apps/game-library/SBOM.md).

## apps/packages/app

Installs on request, and neither bundles nor changes: WSL (MIT, https://github.com/microsoft/WSL), Ubuntu (many open-source licences, https://releases.ubuntu.com) and Docker Desktop (Docker's own terms, not free for larger companies, https://docs.docker.com/subscription/desktop-license/). So no notices are owed. Versions and conditions: [apps/packages/README.md](../apps/packages/README.md).

Our own code and drawings; nothing forked and no code copied. The store reads these at run time; none of it is in Git or in a pack. Read on 2026-12-23:

| Source | Licence | What we use |
|---|---|---|
| [WinGet community list](https://github.com/microsoft/winget-pkgs), from `cdn.winget.microsoft.com` | MIT, Copyright (c) Microsoft Corporation | The list of apps and each app's manifest |
| [UniGetUI](https://github.com/marticliment/UniGetUI), `WebBasedData/screenshot-database-v2.json` | MIT, Copyright (c) 2025 Martí Climent | Addresses of icons and screenshots |
| [GitHub REST API](https://docs.github.com/rest) | GitHub's terms | Project search, releases and pictures, without an account |

Icons and screenshots belong to the apps' makers and are fetched for this user only. Their rights were not checked one by one. If LyfeOS is ever sold, check them and the terms above first. New direct packages: `flate2`, `zip`, `sha2` and `serde`, all MIT OR Apache-2.0. The full list is in [apps/packages/app/SBOM.md](../apps/packages/app/SBOM.md); `r-efi` there offers LGPL as one choice, and MIT is taken.

## Calendar from the taskbar clock (Windhawk, optional)

[Windhawk](https://github.com/ramensoftware/windhawk) 1.7.3, GPL-3.0, Michael Maltsev. Neither bundled, changed nor linked: Settings asks WinGet to install it when the person asks, so no notices are owed. Reason: it already does the loading and unloading safely, which we do not want to write or maintain ourselves. The add-on `apps/calendar/windhawk/taskbar-clock-calendar.wh.cpp` is our own text; Windhawk builds it on the person's PC. Do not put a built copy in a pack.

These published add-ons were read to learn how Windows' clock is built. No code was copied; the names of two Windows functions, and that the button listens for `Tapped`, are facts about Windows: [Taskbar Clock Customization](https://windhawk.net/mods/taskbar-clock-customization) (GPL-3.0) and [WinKlok](https://windhawk.net/mods/winklok) (GPL-3.0-or-later).

## apps/backgrounds

Our own code; nothing forked. Settings shows the pictures. `png` was already in use by the shared logos, and photos are read by Windows' own decoder (WIC). The photos are **not in Git**: Marie keeps them in `D:\LyfeOS\pictures`, and `scripts/build-pack.ps1` puts them in the pack.

Seven photos are under the [Unsplash License](https://unsplash.com/license), checked 2026-12-23: free to use, change and share, also commercially, without asking. Credit is not required, but the window names each photographer. Not allowed: selling a photo unchanged, or collecting them to build a service like Unsplash. We cropped them to 16:9.

| Our name | Photo | Photographer |
|---|---|---|
| Castle in the snow | https://unsplash.com/photos/qzxbTjUhN0U | Kanicnan Intui |
| Snow village | https://unsplash.com/photos/qg7JxmqNjYY | Hyungman Jeon |
| Lake gate | https://unsplash.com/photos/HgHBdQdjAJQ | Chulho Choi |
| Kyoto at night | https://unsplash.com/photos/KyDRCMZlsUo | Julien (@domsson) |
| Fuji over the town | https://unsplash.com/photos/Y0A9rXbn4x0 | Fabio Montello |
| Mountains in the mist | https://unsplash.com/photos/H4hfkUue_KM | Sebastian Herrmann |
| Pagoda over Kyoto | https://unsplash.com/photos/4Q-Rbu8Ipcg | Nathalie Lays |

Three pictures came from Marie, enlarged with Higgsfield: Blossom in the mist, Castle and blossoms, and Ink bamboo. **Their source and licence are unknown**, so keep them for personal use and leave them out of any pack that goes to other people.

The full package list is in [apps/backgrounds/SBOM.md](../apps/backgrounds/SBOM.md).

## apps/dictation (first-party, offline push-to-talk prototype)

Clean-room Dictation code reuses the first-party `lyfe-voice` 0.1.0 capture/PCM/canonical-stdio transport and `settings` 0.1.0 (MIT) conflict settings from `vibe/main` commit `aa63dd8e5e19d9f6f21550a8b1f7ca4efd2b0d25`; `lyfe-voice` is UNLICENSED and grants no redistribution right. New direct Windows-only dependencies are `windows`/`windows-core` 0.101.0 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs, revision `ac9f713f12ba61f08ad93636c7b5d602988b8320`) for documented hotkey, overlay, UI Automation, COM, and Unicode-input APIs. Optional native capture reuses `cpal` 0.18.2 (Apache-2.0, https://github.com/RustAudio/cpal, revision `e1612d5d98152f8dc2a62e1b51ef7cbf4f7f26b7`); development tests use `tempfile` 3.27.0 (MIT OR Apache-2.0, revision `5c8fa12eb584931b4f1bccfde87eb72fbfa7dc61`). The separate `services/voice-transcribe` worker uses `transcribe-cpp` 0.6.0 (MIT, https://github.com/handy-computer/transcribe.cpp, revision `fcdf11ce393741db1bf7a84c9d3b6d74c6684866`, with vendored ggml and miniz, both MIT) and local Cohere Transcribe 2 (Apache-2.0) and Silero VAD (MIT) model files; Dictation no longer uses the GPL TinyASR worker, and no Python, cloud, TTS, LLM, CUDA, or Unsloth component is added. Exact URLs, model hashes, obligations, and preserved notices are in [apps/dictation/THIRD_PARTY.md](../apps/dictation/THIRD_PARTY.md). Complete transitive distribution review remains open.

## WinRust (ideas only, 2026-12-23)

[HuhDept/WinRust](https://github.com/HuhDept/WinRust), MIT OR Apache-2.0, read as of v0.8.8. The idea of trying apps before installing them, and of looking for idle work, came from its README. Its source was not read and no code, art or text was copied, so there is no notice to carry. Its README does not allow Anthropic to train on the project. What was taken and what was left out: [docs/performance/WINRUST-IDEAS.md](performance/WINRUST-IDEAS.md).

## Logos in the model menu (2026-12-23)

`apps/settings/app/art/cli/` holds the marks of Claude, Cursor, GitHub Copilot, Google Gemini, Mistral AI, OpenCode and Qwen, converted from [Simple Icons](https://github.com/simple-icons/simple-icons) 16.41.0, CC0-1.0, no notice needed. CC0 covers the drawings only: names and logos stay trademarks of their owners and are used here only to say which program a model comes from. The OpenAI logo, for Codex and the OpenAI API, comes from Simple Icons 15 (also CC0-1.0), because version 16 no longer has it. Check OpenAI's [brand rules](https://openai.com/brand) before giving LyfeOS to other people. `star.svg` is ours.

The commands in `crates/ai-cli` for known programs come from the [ACP registry](https://github.com/agentclientprotocol/registry). No program is bundled. The layout of the menu follows [T3 Code](https://github.com/pingdotgg/t3code) (MIT); no code or art of it was copied.

## MiniSkydive (ideas only, 2026-12-24)

- [MiG-NJU/MiniSkydive](https://github.com/MiG-NJU/MiniSkydive), main branch as downloaded 2026-12-24, Apache-2.0.
- Used: two ideas for voice control, opening something before the sentence ends and acting when the screen changes. No code, text or model was copied, so it asks for no notice.
- Not integrated because it is Python and its measured speed uses a cloud model. See [VOICE-CONTROL.md](desktop-agent/VOICE-CONTROL.md).

## TerpPilot and DeskDive (ideas only, 2026-12-23)

- [OnlyTerp/TerpPilot](https://github.com/OnlyTerp/TerpPilot), commit `a000186e2090b1fc0c6b8d42a3aef4971a4a5757`, Apache-2.0, Copyright 2026 OnlyTerp, has a NOTICE.
- [lymvista/DeskDive](https://github.com/lymvista/DeskDive), commit `4f8e3b269b7191dd29cfc991b785b59f01165dcf` (v0.4.2), MIT OR Apache-2.0, Copyright (c) 2026 DeskDive contributors, has a NOTICE.

No code, art or text was copied, so there is no notice to carry. Whoever copies code from them later must keep their licence, copyright and NOTICE. Integrated as ideas in Echo rather than forked, because Echo already has the safety gate. What was taken: [VOICE-CONTROL.md](desktop-agent/VOICE-CONTROL.md#open-source-projects-like-it).

## Index

- Monitor: [Argus v0.9.1 integration audit](monitor/ARGUS_AUDIT.md) - Ray-lea/Argus, AGPL-3.0-or-later.
- Monitor: [Argus tray and graph integration](monitor/TRAY_INTEGRATION.md) - native tray inventory and companion contingency.
- Monitor: [Argus fork candidate](monitor/FORK_CANDIDATE.md) - modifications, AGPL obligations and validation.
