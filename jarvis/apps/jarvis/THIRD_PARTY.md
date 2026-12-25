# JARVIS dependency and provenance inventory

Checked 2026-12-20 with `cargo metadata --locked --format-version 1`. The JARVIS prototype is clean-room code. No Explorer, Search, Monitor, Argus, llama.cpp, Strata, Unsloth, POK-Agent, V-Agent, ASR or TTS upstream source was imported into or linked with the crate. For the owner-approved Linux CPU smoke only, an external llama.cpp binary and LFM3 GGUF were placed in ignored `target/` storage and executed; neither is committed or bundled. Upstream documentation, license texts and public model cards were inspected to define the external process boundary and record provenance.

## Rust packages

| Package | Locked version | License metadata |
|---|---:|---|
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| memchr | 2.8.4 | Unlicense OR MIT |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde_core | 1.0.230 | MIT OR Apache-2.0 |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| syn | 3.0.10 | MIT OR Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| zmij | 1.0.23 | MIT |

`jarvis-core 0.1.0` declares no license and has `publish = false`; no distribution license is inferred. `Cargo.lock` is the exact Rust dependency inventory. This is a metadata inventory, not a completed legal audit or generated SBOM.

## External runtime and model candidates

These assets are not included or downloaded by Core. The owner must supply and review them separately.

| Asset | Reference | License | Boundary |
|---|---|---|---|
| `llama.cpp` | Commit `80d05b1e6341d6b2c40833417e9b9ce9ea82d3b7` | MIT | User-supplied `llama-server` child over authenticated loopback HTTP; no linking |
| Qwen3-0.6B / Qwen3-1.7B | Official Qwen model cards | Apache-2.0 | Candidate GGUF only; no file selected or downloaded |
| Granite-4.0-1B | Official IBM model card | Apache-2.0 | Alternative candidate; runtime compatibility not verified |
| SmolLM2-1.7B-Instruct | Official Hugging Face model card | Apache-2.0 | Comparison candidate; not preferred for routing |

### Executed Linux CPU smoke assets

| Asset | Exact provenance | License/terms | Storage and verification |
|---|---|---|---|
| llama.cpp `b13541` Ubuntu x64 `llama-server` | Release `b13541`, commit `fae5626b739704da84f9f84f4a1fc9b287a0eccd`; distinct from the newer API-reference pin above | MIT; upstream copyright notice retained in the ignored runtime directory | Ignored `target/real-inference/`; SHA-256 and size recorded in `docs/jarvis/VERIFICATION.md` |
| `LiquidAI/LFM3-1.7B-GGUF` `LFM3-1.7B-Q4_K_M.gguf` | Official repository revision `cd0c74c575b5c416f3011b5b4c298077f26ca8c2` | `lfm1.0`; commercial use is conditioned on the documented annual-revenue threshold and other terms | Ignored `target/real-inference/`; SHA-256 and size recorded in `docs/jarvis/VERIFICATION.md`; used as primary and same-model stand-in specialist only |
| `LiquidAI/LFM3-1.7B-DFlash2-GGUF` `LFM3-1.7B-DFlash2-Q4_K_M.gguf` (optional, off by default) | Official repository revision `d061c25fbbc1c516a1e0ff077e0195bf860d2277`, checked 2026-12-23 | `lfm1.0`, the same terms as the row above | User-supplied file for the `llama-server` child; not downloaded, not in Git |

The LFM license text includes redistribution notice requirements and a commercial-use limitation; this inventory is not legal approval for distribution or commercial use. Preserve upstream copyright/license notices and review redistribution obligations before packaging any runtime or model. Model license review does not establish tool-calling quality, hardware compatibility, or performance. No model, runtime binary or voice asset is included in Git.
