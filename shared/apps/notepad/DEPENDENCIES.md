# Dependency licenses (SBOM)

Every package in `apps/notepad`'s locked dependency graph, with version,
license, source and reason. Versions and declared license fields were checked
with `cargo metadata --format-version 1 --locked` on 2026-12-21. No package
declares GPL, LGPL, AGPL or SSPL. **Undeclared is not a license grant or legal
clearance**: `notepad`, `design-tokens` and `syntax-highlight` have no
`license` field or license file in this repository. Their earlier MIT/Apache
notes were not supported by the manifests and are corrected here; license
clarification remains a repository owner action.

## Direct dependencies

| Crate | Version | Declared license | Source | Why |
|---|---|---|---|---|
| `design-tokens` | 0.1.0 (in-repo) | **Undeclared** | `crates/design-tokens` (PR #18) | Canonical LyfeOS colors, including `themes.<name>.syntax` and contrast math. Required by the task. |
| `syntax-highlight` | 0.1.0 (in-repo) | **Undeclared** | `crates/syntax-highlight` (PR #65) | Existing dependency-free highlighter for Rust, JSON, TOML, shell, PowerShell and Markdown. Plain text stays the default fast path. |
| `settings` | 0.1.0 (in-repo) | MIT (`apps/settings/LICENSE`) | `apps/settings` | Shared schemas, validation, theme resolution and per-user JSON persistence for Notepad's four settings tabs. |
| `regex` | 1.13.2 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex | Find/replace with regex and Unicode-aware case-insensitive literal search. |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs | Windows only, for the flashcards window, the board and the one-window check. Already in the graph through `design-tokens`; this adds no package. |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde | Serialization for session/autosave files, recent history, the vault index and shared Settings. |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs/json | JSON for `session.json`, `recent.json`, the rebuildable vault index and shared Settings. |

## Transitive dependencies

| Crate | Version | Declared license | Source | Why (pulled in by) |
|---|---|---|---|---|
| `clipboard-config` | 0.1.0 (in-repo) | MIT (`crates/clipboard-config/LICENSE`) | `crates/clipboard-config` | Clipboard preference types used by the shared Settings crate; Notepad does not call Clipboard. |
| `screenshot-config` | 0.1.0 (in-repo) | MIT (`crates/screenshot-config/LICENSE`) | `crates/screenshot-config` | Screenshot preference types used by the shared Settings crate; Notepad does not call Screenshot. |
| `regex-automata` | 0.4.19 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex/tree/master/regex-automata | regex engine (by `regex`) |
| `regex-syntax` | 0.8.12 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex/tree/master/regex-syntax | regex parser (by `regex`) |
| `aho-corasick` | 1.1.5 | Unlicense OR MIT | https://github.com/BurntSushi/aho-corasick | multi-pattern search (by `regex-automata`) |
| `memchr` | 2.8.4 | Unlicense OR MIT | https://github.com/BurntSushi/memchr | byte search primitives (by `regex-automata`, `serde_json`) |
| `serde_core` | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde | serde core traits (by `serde`) |
| `serde_derive` | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde | derive macros (by `serde`) |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | https://github.com/dtolnay/itoa | integer formatting (by `serde_json`) |
| `zmij` | 1.0.23 | MIT | https://github.com/serde-rs/zmij | float formatting (by `serde_json`) |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | https://github.com/dtolnay/proc-macro2 | macro infrastructure (by `serde_derive`, `syn`) |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | https://github.com/dtolnay/quote | macro quoting (by `serde_derive`) |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn | macro parsing (by `serde_derive`) |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | https://github.com/dtolnay/unicode-ident | identifier parsing (by `proc-macro2`, `syn`) |

The Settings follow-up added the in-repo `settings`, `clipboard-config` and
`screenshot-config` packages to Notepad's graph. The graph, clipboard-image,
Inbox, recent-file, palette, and Screenshot-attachment implementations use
existing dependencies or the Rust standard library; these follow-ups added
**no new upstream crates** to Notepad's graph. Screenshot uses Notepad as a
first-party path dependency for the shared attachment writer, activating
Notepad's already audited regex and Settings graphs in Screenshot's binary.
Clipboard's existing `send-to-notepad` command remains the only vault export
CLI command; no Notepad path dependency to Clipboard was added.

## What was deliberately NOT used

- **No UI framework crate.** The framework evaluation (PR #24,
  `docs/design/UI-FRAMEWORK-EVALUATION.md`) has not selected a framework, so
  all logic is headless and the Windows code is hand-written FFI in
  `src/windows.rs` (same convention as `apps/explorer`). Only the board and
  flashcards windows use the shared look of `design-tokens`, and for its types `windows-sys`
  0.61.2 (MIT OR Apache-2.0, https://github.com/microsoft/windows-rs), which
  `design-tokens` already brought in.
- **No `encoding_rs`.** UTF-8/UTF-16 and a clean-room Windows-1252 table are
  implemented in `src/encoding.rs` to keep the graph small and auditable;
  other legacy encodings can be added later behind the same `Encoding` enum.
- **No `proptest`/`quickcheck`.** Property tests use a small deterministic
  xorshift PRNG in `tests/common/mod.rs`.
- **No async runtime, no network crate, no telemetry crate, no `memmap2`.**
  Large files are loaded through a chunked lazy reader over the `FsBackend`
  trait, which also enables the fake-FS failure-injection tests.
- **No Python anywhere in this crate** (build, tests, tools).
