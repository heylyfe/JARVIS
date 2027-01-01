//! The brains and engines Jarvis offers, and how each engine's GitHub release
//! maps to a download for the current platform.

use serde::Serialize;
use std::path::{Path, PathBuf};

use crate::scanner::{self, ScanFinding};
use crate::settings::JarvisSettings;

pub const DEFAULT_MAIN_BRAIN: &str = "lfm3-1.7b";
pub const DEFAULT_BIGGER_BRAIN: &str = "gemma4-12b";

/// One real GGUF file for a catalog model. Every field was checked against
/// the Hugging Face model tree: exact byte size and the published SHA-256
/// (LFS oid).
#[derive(Clone, Copy, Debug, Serialize)]
pub struct QuantChoice {
    /// Short quant name, saved in settings and shown in the UI, such as `Q8_0`.
    pub quant: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub size_bytes: u64,
    pub sha256: Option<&'static str>,
    /// Rough minimum memory when this exact file runs with a small context.
    pub ram_gb: f64,
    pub vram_gb: f64,
    /// Extra honest note, such as VRAM fit on an 8 GB or 16 GB card.
    pub note: &'static str,
    /// The quant setup and the model cards pick first.
    pub recommended: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ModelChoice {
    pub id: &'static str,
    pub name: &'static str,
    pub maker: &'static str,
    /// `main`, `bigger` or `other`.
    pub slot: &'static str,
    /// `Recommended main brain`, `Recommended bigger brain` or empty.
    pub tag: &'static str,
    pub params: &'static str,
    pub license: &'static str,
    pub source_url: &'static str,
    pub summary: &'static str,
    /// Lower-case words to look for in a model file name. A `+` joins words
    /// that must all be present (`gemma+12b`).
    pub match_keywords: &'static [&'static str],
    /// Real GGUF files available for this model, at least one.
    pub quants: &'static [QuantChoice],
}

/// Picks the largest quant whose rough VRAM minimum fits the detected total
/// VRAM. `None` when the PC did not report VRAM or no quant fits.
pub fn recommend_quant(
    quants: &[QuantChoice],
    vram_total_bytes: Option<u64>,
) -> Option<(usize, String)> {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let bytes = vram_total_bytes.filter(|bytes| *bytes > 0)?;
    let capacity_gib = bytes as f64 / GIB;
    let mut best: Option<usize> = None;
    for (index, quant) in quants.iter().enumerate() {
        if quant.vram_gb <= capacity_gib
            && best.is_none_or(|current| quant.vram_gb > quants[current].vram_gb)
        {
            best = Some(index);
        }
    }
    let best = best?;
    let shown = if (capacity_gib - capacity_gib.round()).abs() < 0.05 {
        format!("{capacity_gib:.0}")
    } else {
        format!("{capacity_gib:.1}")
    };
    Some((best, format!("fits in {shown} GB VRAM")))
}

impl ModelChoice {
    /// The quant picked by default.
    pub fn default_quant(&self) -> &'static QuantChoice {
        self.quants
            .iter()
            .find(|quant| quant.recommended)
            .unwrap_or(&self.quants[0])
    }

    /// The quant with this short name, ignoring upper/lower case.
    pub fn quant(&self, id: &str) -> Option<&'static QuantChoice> {
        self.quants
            .iter()
            .find(|quant| quant.quant.eq_ignore_ascii_case(id.trim()))
    }
}

const LFM_FILE_Q8: &str = "LFM3-1.7B-Q8_0.gguf";

pub const MODELS: &[ModelChoice] = &[
    ModelChoice {
        id: "lfm3-1.7b",
        name: "LFM 3 1.7B",
        maker: "Liquid AI",
        slot: "main",
        tag: "Recommended main brain",
        params: "1.7B",
        license: "LFM Open License 1.0",
        source_url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF",
        summary: "Small, fast main brain. Quick commands and short spoken replies.",
        match_keywords: &["lfm3", "lfm-3", "lfm+1.7b"],
        quants: &[
            QuantChoice {
                quant: "Q8_0",
                file: LFM_FILE_Q8,
                url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/main/LFM3-1.7B-Q8_0.gguf",
                size_bytes: 1_846_238_496,
                sha256: Some("8f6b24182258205e9e01e21f1f24a1f208c1e8115578825d202ce39976af20b6"),
                ram_gb: 2.4,
                vram_gb: 2.8,
                note: "Default quant for LFM 3 1.7B.",
                recommended: true,
            },
            QuantChoice {
                quant: "Q4_K_M",
                file: "LFM3-1.7B-Q4_K_M.gguf",
                url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/main/LFM3-1.7B-Q4_K_M.gguf",
                size_bytes: 1_099_627_808,
                sha256: Some("3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4"),
                ram_gb: 1.5,
                vram_gb: 2.0,
                note: "Smallest useful LFM quant; best when memory is tight.",
                recommended: false,
            },
            QuantChoice {
                quant: "Q5_K_M",
                file: "LFM3-1.7B-Q5_K_M.gguf",
                url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/main/LFM3-1.7B-Q5_K_M.gguf",
                size_bytes: 1_258_663_200,
                sha256: Some("41e51fb0be5f472d323055f2734d986d5a2429570973508fa6322f3f07f6d7f3"),
                ram_gb: 1.7,
                vram_gb: 2.2,
                note: "Middle size; a little better than Q4_K_M.",
                recommended: false,
            },
            QuantChoice {
                quant: "Q6_K",
                file: "LFM3-1.7B-Q6_K.gguf",
                url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/main/LFM3-1.7B-Q6_K.gguf",
                size_bytes: 1_427_638_304,
                sha256: Some("54e1bd947c77167823d45bf495f1c3e2d226ca7fb242f83cfa141ee3a6ab55c6"),
                ram_gb: 1.9,
                vram_gb: 2.4,
                note: "Close to Q8_0 quality, smaller file.",
                recommended: false,
            },
            QuantChoice {
                quant: "F16",
                file: "LFM3-1.7B-F16.gguf",
                url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/main/LFM3-1.7B-F16.gguf",
                size_bytes: 3_466_626_336,
                sha256: Some("b7ab8b69a85e4dfbf62cdfd0e02d7d051ed09f2c5b84c701771dddb073b85970"),
                ram_gb: 4.2,
                vram_gb: 4.6,
                note: "Unquantised reference; the biggest LFM file.",
                recommended: false,
            },
        ],
    },
    ModelChoice {
        id: "gemma4-12b",
        name: "Gemma 4 12B",
        maker: "Google",
        slot: "bigger",
        tag: "Recommended bigger brain",
        params: "12B",
        license: "Gemma 4 terms (tested file: Apache-2.0)",
        source_url: "https://huggingface.co/huihui-ai/Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-GGUF",
        summary: "Bigger, better brain for long or hard requests. The Q4_K file is about 7.4 GB; the 23.8 GB bf16 file is skipped.",
        match_keywords: &["gemma+12b"],
        quants: &[QuantChoice {
            quant: "Q4_K",
            file: "Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-Q4_K.gguf",
            url: "https://huggingface.co/huihui-ai/Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-GGUF/resolve/main/Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-Q4_K.gguf",
            size_bytes: 7_381_382_240,
            sha256: Some("8cfe39c96b966b2bc99d908315404914e9128fb35e134ca36f1a199507d6da6b"),
            ram_gb: 8.8,
            vram_gb: 8.6,
            note: "About 8.6 GB VRAM fits it fully on a 16 GB card. An 8 GB card only fits part of it, and the rest spills to RAM and is slower.",
            recommended: true,
        }],
    },
    ModelChoice {
        id: "qwen3-1.7b",
        name: "Qwen3 1.7B",
        maker: "Qwen",
        slot: "other",
        tag: "",
        params: "1.7B",
        license: "Apache-2.0",
        source_url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF",
        summary: "Strong small all-rounder; good at structured commands and a free fallback.",
        match_keywords: &["qwen3+1.7b", "qwen-3-1.7b"],
        quants: &[
            QuantChoice {
                quant: "Q4_K_M",
                file: "Qwen3-1.7B-Q4_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf",
                size_bytes: 1_107_409_472,
                sha256: Some("b139949c5bd74937ad8ed8c8cf3d9ffb1e99c866c823204dc42c0d91fa181897"),
                ram_gb: 1.5,
                vram_gb: 2.0,
                note: "Default quant.",
                recommended: true,
            },
            QuantChoice {
                quant: "Q5_K_M",
                file: "Qwen3-1.7B-Q5_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q5_K_M.gguf",
                size_bytes: 1_257_880_128,
                sha256: Some("b0949de5b2e06cbed6aa96517f9bd8afb334584b6f95ee83479292ff4bdd8ed3"),
                ram_gb: 1.7,
                vram_gb: 2.2,
                note: "A small quality step up.",
                recommended: false,
            },
            QuantChoice {
                quant: "Q6_K",
                file: "Qwen3-1.7B-Q6_K.gguf",
                url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q6_K.gguf",
                size_bytes: 1_417_755_200,
                sha256: Some("6a9cadec4883df6f3efcf337103479dcc6a3efa9f5f8cc64a904dba57808207a"),
                ram_gb: 1.9,
                vram_gb: 2.4,
                note: "Close to Q8_0 quality.",
                recommended: false,
            },
            QuantChoice {
                quant: "Q8_0",
                file: "Qwen3-1.7B-Q8_0.gguf",
                url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q8_0.gguf",
                size_bytes: 1_834_426_944,
                sha256: Some("0becaa825564295d82e9af4d008bca5f8b7f5f73bf1c6a0b58f7c53ef26b47fd"),
                ram_gb: 2.4,
                vram_gb: 2.8,
                note: "Largest standard quant here.",
                recommended: false,
            },
        ],
    },
    ModelChoice {
        id: "granite-4.0-1b",
        name: "Granite 4.0 1B",
        maker: "IBM",
        slot: "other",
        tag: "",
        params: "1B",
        license: "Apache-2.0",
        source_url: "https://huggingface.co/ibm-granite/granite-4.0-1b-GGUF",
        summary: "Permissive enterprise model; steady at tool calls with a small memory footprint.",
        match_keywords: &["granite+1b", "granite-4.0-1b"],
        quants: &[
            QuantChoice {
                quant: "Q4_K_M",
                file: "granite-4.0-1b-Q4_K_M.gguf",
                url: "https://huggingface.co/ibm-granite/granite-4.0-1b-GGUF/resolve/main/granite-4.0-1b-Q4_K_M.gguf",
                size_bytes: 1_023_645_440,
                sha256: Some("22ec0f9cc99a90185312de3c882c84e7bd6789bdd050389844380a01a831d7f1"),
                ram_gb: 1.2,
                vram_gb: 1.5,
                note: "Default quant.",
                recommended: true,
            },
            QuantChoice {
                quant: "Q5_K_M",
                file: "granite-4.0-1b-Q5_K_M.gguf",
                url: "https://huggingface.co/ibm-granite/granite-4.0-1b-GGUF/resolve/main/granite-4.0-1b-Q5_K_M.gguf",
                size_bytes: 1_178_310_400,
                sha256: Some("3d977db90ec00a2152cc3cdb788f7273c6258f49394a914046cc90c266831598"),
                ram_gb: 1.4,
                vram_gb: 1.8,
                note: "A small quality step up.",
                recommended: false,
            },
            QuantChoice {
                quant: "Q6_K",
                file: "granite-4.0-1b-Q6_K.gguf",
                url: "https://huggingface.co/ibm-granite/granite-4.0-1b-GGUF/resolve/main/granite-4.0-1b-Q6_K.gguf",
                size_bytes: 1_342_641_920,
                sha256: Some("c6799eecde3b056e57c756c84cfb6535f6cbaaebcb0dfca197d564b1d2f28455"),
                ram_gb: 1.8,
                vram_gb: 2.2,
                note: "Close to Q8_0 quality.",
                recommended: false,
            },
            QuantChoice {
                quant: "Q8_0",
                file: "granite-4.0-1b-Q8_0.gguf",
                url: "https://huggingface.co/ibm-granite/granite-4.0-1b-GGUF/resolve/main/granite-4.0-1b-Q8_0.gguf",
                size_bytes: 1_737_791_232,
                sha256: Some("0660c20c3d3d3672b90f0468f62dc128a82a6e3ee2ec05d310d242969be06140"),
                ram_gb: 2.2,
                vram_gb: 2.6,
                note: "Largest standard quant here.",
                recommended: false,
            },
        ],
    },
    ModelChoice {
        id: "smollm2-1.7b",
        name: "SmolLM2 1.7B Instruct",
        maker: "Hugging Face",
        slot: "other",
        tag: "",
        params: "1.7B",
        license: "Apache-2.0",
        source_url: "https://huggingface.co/HuggingFaceTB/SmolLM2-1.7B-Instruct-GGUF",
        summary: "Tiny general model; a good fallback when memory is tight.",
        match_keywords: &["smollm2"],
        quants: &[QuantChoice {
            quant: "Q4_K_M",
            file: "smollm2-1.7b-instruct-q4_k_m.gguf",
            url: "https://huggingface.co/HuggingFaceTB/SmolLM2-1.7B-Instruct-GGUF/resolve/main/smollm2-1.7b-instruct-q4_k_m.gguf",
            size_bytes: 1_055_609_536,
            sha256: Some("decd2598bc2c8ed08c19adc3c8fdd461ee19ed5708679d1c54ef54a5a30d4f33"),
            ram_gb: 1.5,
            vram_gb: 2.0,
            note: "The repository publishes only this GGUF.",
            recommended: true,
        }],
    },
    ModelChoice {
        id: "qwen3-0.6b",
        name: "Qwen3 0.6B",
        maker: "Qwen",
        slot: "other",
        tag: "",
        params: "0.6B",
        license: "Apache-2.0",
        source_url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF",
        summary: "Lightest option; the fastest replies, with less accuracy on hard requests.",
        match_keywords: &["qwen3+0.6b", "qwen-3-0.6b"],
        quants: &[
            QuantChoice {
                quant: "Q4_K_M",
                file: "Qwen3-0.6B-Q4_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B-Q4_K_M.gguf",
                size_bytes: 396_705_472,
                sha256: Some("ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a"),
                ram_gb: 0.8,
                vram_gb: 1.0,
                note: "Default quant.",
                recommended: true,
            },
            QuantChoice {
                quant: "Q5_K_M",
                file: "Qwen3-0.6B-Q5_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B-Q5_K_M.gguf",
                size_bytes: 444_415_680,
                sha256: Some("03c6e2127d155b89c21a512954010486b1e00e1a9eebdfad650d03b53ab4c74a"),
                ram_gb: 0.9,
                vram_gb: 1.2,
                note: "A small quality step up.",
                recommended: false,
            },
            QuantChoice {
                quant: "Q6_K",
                file: "Qwen3-0.6B-Q6_K.gguf",
                url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B-Q6_K.gguf",
                size_bytes: 495_107_776,
                sha256: Some("1c15a88244c9e852516e5ba0e394fc97f2182f1f2757413fb99fe6a9214c033b"),
                ram_gb: 1.1,
                vram_gb: 1.4,
                note: "Close to Q8_0 quality.",
                recommended: false,
            },
            QuantChoice {
                quant: "Q8_0",
                file: "Qwen3-0.6B-Q8_0.gguf",
                url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B-Q8_0.gguf",
                size_bytes: 639_447_744,
                sha256: Some("e150ed544dfe6016930c026a93913a5e3184181ebfe6ab2223ae01dd0491784c"),
                ram_gb: 1.4,
                vram_gb: 1.8,
                note: "Largest standard quant here.",
                recommended: false,
            },
        ],
    },
];

/// Silero VAD shipped in the `voice` folder. It gates every speech model so
/// silence never reaches a model that invents sentences.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SpeechVad {
    pub file: &'static str,
    pub url: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
    pub revision: &'static str,
    pub license: &'static str,
}

pub const SILERO_VAD: SpeechVad = SpeechVad {
    file: "silero-vad-v6.2-F32.gguf",
    url: "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/a9b2d61c20ae4ddf3644edb34969e8185a485448/silero-vad-v6.2-F32.gguf",
    size_bytes: 1_241_056,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
    revision: "a9b2d61c20ae4ddf3644edb34969e8185a485448",
    license: "MIT",
};

/// One speech-to-text engine people can pick in Settings → Listening. This is
/// a separate list from the brain models so speech models never show up as a
/// brain. Every download link points at the pinned Hugging Face revision.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SpeechModelChoice {
    pub id: &'static str,
    pub name: &'static str,
    /// One line shown under the name.
    pub summary: &'static str,
    pub license: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub revision: &'static str,
    pub size_bytes: u64,
    pub sha256: Option<&'static str>,
    /// Peak memory when running the model, including the mapped file.
    pub memory_gb: f64,
    pub memory_text: &'static str,
    /// True for TinyASR, which comes with JARVIS and has no download.
    pub included: bool,
    pub default: bool,
    /// True when the model can be told which language to expect.
    pub supports_language: bool,
    /// True when the model can listen in French.
    pub supports_french: bool,
    pub note: &'static str,
}

pub const DEFAULT_SPEECH_MODEL: &str = "cohere-transcribe-2-nano";
/// Models at or below this memory size may read drafts at pauses. Bigger
/// models skip it so a draft never delays the final text.
pub const PAUSE_DRAFT_MAX_MEMORY_GB: f64 = 1.2;

pub const SPEECH_MODELS: &[SpeechModelChoice] = &[
    SpeechModelChoice {
        id: "cohere-transcribe-2-nano",
        name: "Cohere Transcribe 2 Nano",
        summary: "Default. Good and quick.",
        license: "Apache-2.0",
        file: "cohere-transcribe-2.0-nano-Q8_0.gguf",
        url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q8_0.gguf",
        revision: "e964315c3683c5c767418452ccce0819f455ac11",
        size_bytes: 527_797_280,
        sha256: Some("2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89"),
        memory_gb: 0.7,
        memory_text: "0.7 GB",
        included: false,
        default: true,
        supports_language: true,
        supports_french: true,
        note: "Works in English and French.",
    },
    SpeechModelChoice {
        id: "cohere-transcribe-2",
        name: "Cohere Transcribe 2",
        summary: "Most accurate, needs more memory.",
        license: "Apache-2.0",
        file: "cohere-transcribe-2.0-Q8_0.gguf",
        url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf/resolve/c5ee570b152bafdede71a08da15a10526d889209/cohere-transcribe-2.0-Q8_0.gguf",
        revision: "c5ee570b152bafdede71a08da15a10526d889209",
        size_bytes: 2_352_361_856,
        sha256: Some("5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca"),
        memory_gb: 2.4,
        memory_text: "2.4 GB",
        included: false,
        default: false,
        supports_language: true,
        supports_french: true,
        note: "Works in English and French. Slower than Nano.",
    },
    SpeechModelChoice {
        id: "qwen3-asr-1.7b",
        name: "Qwen3-ASR 1.7B",
        summary: "About as accurate, slower.",
        license: "Apache-2.0",
        file: "Qwen3-ASR-1.7B-Q8_0.gguf",
        url: "https://huggingface.co/handy-computer/Qwen3-ASR-1.7B-gguf/resolve/0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f/Qwen3-ASR-1.7B-Q8_0.gguf",
        revision: "0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f",
        size_bytes: 2_185_030_624,
        sha256: Some("9a0d81792dfea2d5f278b8a63deb3ea6e02139ce42c2301f32ea19c4f77526b7"),
        memory_gb: 2.5,
        memory_text: "2.5 GB",
        included: false,
        default: false,
        supports_language: true,
        supports_french: true,
        note: "Works in English and French. Takes about two seconds per command.",
    },
    SpeechModelChoice {
        id: "parakeet-ultra",
        name: "Parakeet Ultra",
        summary: "Quick, best for English.",
        license: "CC-BY-4.0",
        file: "parakeet-ultra-Q8_0.gguf",
        url: "https://huggingface.co/handy-computer/parakeet-ultra-gguf/resolve/a1539be1b849ea7463b88343e5277b370d0c4ea9/parakeet-ultra-Q8_0.gguf",
        revision: "a1539be1b849ea7463b88343e5277b370d0c4ea9",
        size_bytes: 740_363_168,
        sha256: Some("007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59"),
        memory_gb: 1.2,
        memory_text: "1.2 GB",
        included: false,
        default: false,
        supports_language: false,
        supports_french: false,
        note: "Cannot be told which language to expect, so it is not the French choice. French commands need another model.",
    },
    SpeechModelChoice {
        id: "tinyasr",
        name: "TinyASR",
        summary: "Smallest, comes with JARVIS.",
        license: "GPL-3.0 (separate worker)",
        file: "",
        url: "",
        revision: "",
        size_bytes: 0,
        sha256: None,
        memory_gb: 0.14,
        memory_text: "0.14 GB",
        included: true,
        default: false,
        supports_language: true,
        supports_french: false,
        note: "Comes with JARVIS in the voice folder as its own GPL worker. English only without the extra French pack.",
    },
];

pub fn speech_model(id: &str) -> Option<&'static SpeechModelChoice> {
    SPEECH_MODELS.iter().find(|choice| choice.id == id)
}

/// Where a downloaded speech model lives: `<models folder>/speech/<file>`.
pub fn speech_model_path(models_dir: &Path, choice: &SpeechModelChoice) -> Option<PathBuf> {
    if choice.included || choice.file.is_empty() {
        return None;
    }
    Some(models_dir.join("speech").join(choice.file))
}

/// True when the exact pinned speech model file is present with the expected
/// byte size. A missing, half-downloaded or damaged file is not ready.
pub fn speech_model_ready(models_dir: &Path, choice: &SpeechModelChoice) -> bool {
    if choice.included {
        return true;
    }
    speech_model_path(models_dir, choice).is_some_and(|path| {
        path.is_file()
            && std::fs::metadata(&path)
                .map(|meta| meta.len() == choice.size_bytes)
                .unwrap_or(false)
    })
}

/// Plain words when the pinned speech model file is present but wrong-sized.
pub fn speech_model_problem(models_dir: &Path, choice: &SpeechModelChoice) -> Option<String> {
    let path = speech_model_path(models_dir, choice)?;
    let meta = std::fs::metadata(&path).ok().filter(|meta| meta.is_file())?;
    if meta.len() == choice.size_bytes {
        return None;
    }
    Some(format!(
        "{} is incomplete or damaged ({} bytes, expected {} bytes). Download it again.",
        choice.file,
        meta.len(),
        choice.size_bytes
    ))
}

pub fn model(id: &str) -> Option<&'static ModelChoice> {
    MODELS.iter().find(|choice| choice.id == id)
}

/// Resolves a saved model quant, falling back to that model's default quant
/// when the saved value does not exist for the model.
pub fn resolve_quant(model_id: &str, requested: &str) -> Option<(&'static ModelChoice, &'static QuantChoice)> {
    let choice = model(model_id)?;
    let quant = choice.quant(requested).unwrap_or_else(|| choice.default_quant());
    Some((choice, quant))
}

/// Finds the quant whose exact file name is in `text` (a path or file name).
pub fn quant_for_file(choice: &ModelChoice, text: &str) -> Option<&'static QuantChoice> {
    let name = Path::new(text)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(text);
    choice
        .quants
        .iter()
        .find(|quant| quant.file.eq_ignore_ascii_case(name))
}

pub fn model_matches(choice: &ModelChoice, text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    choice.match_keywords.iter().any(|keyword| {
        if let Some((a, b)) = keyword.split_once('+') {
            text.contains(a) && text.contains(b)
        } else {
            text.contains(keyword)
        }
    })
}

/// Finds the catalogue model whose keywords appear in `text`, e.g. an old
/// settings value like "Gemma 4 12B".
pub fn model_for_text(text: &str) -> Option<&'static ModelChoice> {
    MODELS.iter().find(|choice| model_matches(choice, text))
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct AssetRule {
    pub os: &'static str,
    pub arch: &'static str,
    pub contains: &'static str,
    pub exclude: &'static [&'static str],
    pub label: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Platform {
    pub os: &'static str,
    pub arch: &'static str,
}

impl Platform {
    pub fn current() -> Self {
        let os = if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else {
            "other"
        };
        let arch = if cfg!(target_arch = "x86_64") {
            "x86_64"
        } else if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else {
            "other"
        };
        Self { os, arch }
    }

    pub fn label(&self) -> String {
        format!("{}-{}", self.os, self.arch)
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct EngineChoice {
    pub id: &'static str,
    pub name: &'static str,
    /// `Built-in headless engine` or `External local engine`.
    pub role: &'static str,
    pub repo: &'static str,
    pub summary: &'static str,
    /// What this engine needs before it can run, shown in setup and Engines.
    pub needs: &'static str,
    /// True for llama.cpp: Jarvis starts and stops it headless.
    pub managed_headless: bool,
    pub binary_names: &'static [&'static str],
    pub rules: &'static [AssetRule],
    pub note: &'static str,
}

const LLAMA: &[AssetRule] = &[
    AssetRule {
        os: "linux",
        arch: "x86_64",
        contains: "bin-ubuntu-vulkan-x64",
        exclude: &["cuda", "sycl", "openvino", "s390x", "cudart"],
        label: "Vulkan (recommended)",
    },
    AssetRule {
        os: "linux",
        arch: "x86_64",
        contains: "bin-ubuntu-x64",
        exclude: &["vulkan", "cuda", "sycl", "openvino", "s390x", "cudart"],
        label: "CPU",
    },
    AssetRule {
        os: "linux",
        arch: "aarch64",
        contains: "bin-ubuntu-vulkan-arm64",
        exclude: &["cudart"],
        label: "Vulkan (recommended)",
    },
    AssetRule {
        os: "linux",
        arch: "aarch64",
        contains: "bin-ubuntu-arm64",
        exclude: &["vulkan", "cuda", "sycl", "cudart"],
        label: "CPU",
    },
    AssetRule {
        os: "windows",
        arch: "x86_64",
        contains: "bin-win-vulkan-x64",
        exclude: &["cuda", "rocm", "sycl", "opencl", "cudart"],
        label: "Vulkan (recommended)",
    },
    AssetRule {
        os: "windows",
        arch: "x86_64",
        contains: "bin-win-cpu-x64",
        exclude: &[],
        label: "CPU",
    },
    AssetRule {
        os: "windows",
        arch: "aarch64",
        contains: "bin-win-vulkan-arm64",
        exclude: &["cudart"],
        label: "Vulkan (recommended)",
    },
    AssetRule {
        os: "windows",
        arch: "aarch64",
        contains: "bin-win-cpu-arm64",
        exclude: &[],
        label: "CPU",
    },
];

const STRATA: &[AssetRule] = &[
    AssetRule {
        os: "linux",
        arch: "x86_64",
        contains: "strata-control-",
        exclude: &["cuda", "hip", "sycl", "macos", "windows", "aarch64", ".sig"],
        label: "Strata control (headless, recommended)",
    },
    AssetRule {
        os: "linux",
        arch: "aarch64",
        contains: "strata-control-",
        exclude: &["cuda", "hip", "sycl", "macos", "windows", "x86_64", ".sig"],
        label: "Strata control (headless, recommended)",
    },
    AssetRule {
        os: "windows",
        arch: "x86_64",
        contains: "strata-control-",
        exclude: &["cuda", "hip", "sycl", "macos", "linux", "aarch64", ".sig"],
        label: "Strata control (headless, recommended)",
    },
];

const MAGNITUDE: &[AssetRule] = &[
    AssetRule {
        os: "linux",
        arch: "x86_64",
        contains: "magnitude-cli-only-linux-x64-gnu",
        exclude: &["desktop"],
        label: "Magnitude CLI server (complete package, headless)",
    },
    AssetRule {
        os: "linux",
        arch: "aarch64",
        contains: "magnitude-cli-only-linux-arm64-gnu",
        exclude: &["desktop"],
        label: "Magnitude CLI server (complete package, headless)",
    },
    AssetRule {
        os: "windows",
        arch: "x86_64",
        contains: "magnitude-cli-only-windows-x64-msvc",
        exclude: &["desktop"],
        label: "Magnitude CLI server (complete package, headless)",
    },
    AssetRule {
        os: "windows",
        arch: "aarch64",
        contains: "magnitude-cli-only-windows-arm64-msvc",
        exclude: &["desktop"],
        label: "Magnitude CLI server (complete package, headless)",
    },
];

const UNSLOTH: &[AssetRule] = &[
    AssetRule {
        os: "linux",
        arch: "x86_64",
        contains: "Unsloth-Desktop-Linux.AppImage",
        exclude: &[],
        label: "AppImage (desktop app)",
    },
    AssetRule {
        os: "linux",
        arch: "aarch64",
        contains: "Unsloth-Desktop-Ubuntu-ARM64.deb",
        exclude: &[],
        label: "ARM64 package (desktop app)",
    },
    AssetRule {
        os: "windows",
        arch: "x86_64",
        contains: "Unsloth-Desktop-Windows-x64.exe",
        exclude: &[],
        label: "Installer (desktop app)",
    },
    AssetRule {
        os: "windows",
        arch: "aarch64",
        contains: "Unsloth-Desktop-Windows-ARM64.exe",
        exclude: &[],
        label: "ARM64 installer (desktop app)",
    },
];

pub const ENGINES: &[EngineChoice] = &[
    EngineChoice {
        id: "llama.cpp",
        name: "llama.cpp",
        role: "Built-in headless engine",
        repo: "ggml-org/llama.cpp",
        summary: "The local engine Jarvis runs today. Jarvis starts llama-server with no window and no web UI.",
        needs: "Works on CPU, or uses a Vulkan graphics card for faster replies. No extra files or setup.",
        managed_headless: true,
        binary_names: &["llama-server"],
        rules: LLAMA,
        note: "Uses the latest GitHub build release that has a binary for this PC. Vulkan builds use the graphics card; the CPU build works on any PC.",
    },
    EngineChoice {
        id: "strata",
        name: "Strata",
        role: "External local engine",
        repo: "Niko1221/Strata",
        summary: "The Strata backend over its local API. Jarvis downloads the headless control package, not the desktop window, and starts it headless on loopback.",
        needs: "Needs a Strata run config (made by Strata once) and a model Strata can load. `strata serve` uses that config, not the Jarvis GGUF choice.",
        managed_headless: true,
        binary_names: &["strata-control", "strata"],
        rules: STRATA,
        note: "Strata control package from the latest Strata release. Start runs the installed Strata terminal package with `strata serve` on loopback, using your saved Strata run config.",
    },
    EngineChoice {
        id: "magnitude",
        name: "Magnitude",
        role: "External local engine",
        repo: "magnitudedev/magnitude",
        summary: "Magnitude's local backend for the bigger brain. Jarvis downloads the complete headless CLI package, not the desktop app, and starts it headless on loopback.",
        needs: "Runs `magnitude serve`; it manages its own model files in ~/.magnitude/models and installs its inference engine on first start.",
        managed_headless: true,
        binary_names: &["magnitude", "magnitude-cli"],
        rules: MAGNITUDE,
        note: "Magnitude CLI-only package from the latest GitHub release. Start runs `magnitude serve` on loopback; stop asks it to shut down.",
    },
    EngineChoice {
        id: "unsloth-studio",
        name: "Unsloth Studio",
        role: "External local engine",
        repo: "unslothai/unsloth",
        summary: "Unsloth Studio's local API. This release is a desktop app with its own window; Jarvis never starts it.",
        needs: "Desktop app with its own window; Jarvis stores the file only and never starts it.",
        managed_headless: false,
        binary_names: &[
            "Unsloth-Desktop-Linux.AppImage",
            "Unsloth-Desktop-Ubuntu.deb",
            "Unsloth-Desktop-Windows-x64.exe",
            "Unsloth-Desktop-Windows.exe",
        ],
        rules: UNSLOTH,
        note: "Unsloth publishes a desktop app, not a headless engine. Jarvis stores the file but does not open a window for you.",
    },
];

pub fn engine(id: &str) -> Option<&'static EngineChoice> {
    ENGINES.iter().find(|choice| choice.id == id)
}

/// Where downloaded engines live: `<models folder>/engines/<engine id>`.
/// Magnitude must sit under `.../cli/<version>/` to find its own service.
pub fn engine_root(models_dir: &Path, engine_id: &str) -> PathBuf {
    if engine_id == "magnitude" {
        models_dir.join("engines").join(engine_id).join("cli")
    } else {
        models_dir.join("engines").join(engine_id)
    }
}

/// The folder name for a release tag inside the engine folder. Magnitude tags
/// look like `@magnitudedev/cli@0.3.52`; its folder is just `0.3.52`.
pub fn install_tag(engine_id: &str, tag: &str) -> String {
    if engine_id == "magnitude" {
        let version = tag.rsplit('@').next().filter(|part| !part.is_empty());
        return safe_component(version.unwrap_or(tag));
    }
    safe_component(tag)
}

/// Finds the model file for a brain: the models folder first, then imports.
/// Any quant of the model counts.
pub fn detect_model(
    settings: &JarvisSettings,
    choice: &ModelChoice,
    folder_findings: &[ScanFinding],
) -> Option<(PathBuf, bool, u64)> {
    for quant in choice.quants {
        if let Some(found) = detect_quant(settings, quant, folder_findings) {
            return Some(found);
        }
    }
    if let Some(finding) = folder_findings
        .iter()
        .find(|finding| finding.ok && model_matches(choice, &finding.name))
    {
        return Some((finding.path.clone(), finding.already_imported, finding.size_bytes));
    }
    for imported in &settings.imported_models {
        if model_matches(choice, &imported.name) && Path::new(&imported.path).is_file() {
            return Some((imported.path.clone(), true, imported.size_bytes));
        }
    }
    None
}

/// Finds one exact quant file of a model in the models folder or imports.
pub fn detect_quant(
    settings: &JarvisSettings,
    quant: &QuantChoice,
    folder_findings: &[ScanFinding],
) -> Option<(PathBuf, bool, u64)> {
    if let Some(finding) = folder_findings.iter().find(|finding| {
        finding.ok && finding.name.eq_ignore_ascii_case(quant.file)
    }) {
        return Some((finding.path.clone(), finding.already_imported, finding.size_bytes));
    }
    for imported in &settings.imported_models {
        if imported.name.eq_ignore_ascii_case(quant.file) && Path::new(&imported.path).is_file() {
            return Some((imported.path.clone(), true, imported.size_bytes));
        }
    }
    None
}

/// Finds the model file for a brain in the current models folder and imports.
/// A file with a valid GGUF header whose catalog size is wrong still counts as
/// present here, so Echo settings can load and the engine start reports the
/// plain size error instead of saying the model is missing.
pub fn find_model_file(settings: &JarvisSettings, choice: &ModelChoice) -> Option<PathBuf> {
    let folder = scanner::scan_models_folder(
        &settings.models_dir,
        &settings.imported_models,
        &settings.models_dir,
    );
    let findings = folder.map(|report| report.findings).unwrap_or_default();
    if let Some((path, _, _)) = detect_model(settings, choice, &findings) {
        return Some(path);
    }
    findings
        .iter()
        .find(|finding| {
            finding.version.is_some()
                && (choice
                    .quants
                    .iter()
                    .any(|quant| quant.file.eq_ignore_ascii_case(&finding.name))
                    || model_matches(choice, &finding.name))
        })
        .map(|finding| finding.path.clone())
}

/// Exact byte size for a file name listed in the catalog, if it is one.
pub fn catalog_file_size(name: &str) -> Option<(&'static str, u64)> {
    MODELS
        .iter()
        .flat_map(|choice| choice.quants.iter())
        .find(|quant| quant.file.eq_ignore_ascii_case(name))
        .map(|quant| (quant.file, quant.size_bytes))
}

/// The catalog model that owns this exact file name, with the words that
/// identify its GGUF metadata. `None` for files the catalog does not list.
pub fn catalog_model_identity(name: &str) -> Option<(&'static str, &'static [&'static str])> {
    MODELS.iter().find_map(|choice| {
        choice
            .quants
            .iter()
            .any(|quant| quant.file.eq_ignore_ascii_case(name))
            .then_some((choice.name, choice.match_keywords))
    })
}

/// A plain explanation when a known catalog model file is present but bad,
/// such as a corrupt header or a wrong size. `None` when no bad file matches.
pub fn model_problem(
    settings: &JarvisSettings,
    choice: &ModelChoice,
    findings: &[ScanFinding],
) -> Option<String> {
    for finding in findings.iter().filter(|finding| !finding.ok) {
        let is_this_model = choice
            .quants
            .iter()
            .any(|quant| quant.file.eq_ignore_ascii_case(&finding.name))
            || model_matches(choice, &finding.name);
        if is_this_model {
            if let Some(problem) = &finding.problem {
                return Some(format!("{}: {problem}", finding.name));
            }
        }
    }
    for imported in &settings.imported_models {
        if !choice
            .quants
            .iter()
            .any(|quant| quant.file.eq_ignore_ascii_case(&imported.name))
        {
            continue;
        }
        if let Some((_, expected)) = catalog_file_size(&imported.name) {
            if imported.size_bytes != expected {
                return Some(format!(
                    "{}: Wrong file size. Expected {} bytes, found {} bytes. The file is incomplete or damaged.",
                    imported.name, expected, imported.size_bytes
                ));
            }
        }
    }
    None
}

/// Reduces a release tag or file name to a safe single path component.
pub fn safe_component(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('.').to_string();
    if cleaned.is_empty() {
        "download".to_string()
    } else {
        cleaned
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundEngine {
    pub path: PathBuf,
    pub version: Option<String>,
    pub in_models_folder: bool,
}

/// Finds an installed engine binary in the models folder, then on PATH.
pub fn find_installed(choice: &EngineChoice, models_dir: &Path, extra_binary: Option<&Path>) -> Option<FoundEngine> {
    if let Some(extra) = extra_binary {
        if is_engine_file(extra, choice) {
            return Some(FoundEngine {
                path: extra.to_path_buf(),
                version: None,
                in_models_folder: extra.starts_with(models_dir),
            });
        }
    }
    let root = engine_root(models_dir, choice.id);
    if let Some(found) = find_in_dir(&root, choice, models_dir, 4) {
        return Some(found);
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in choice.binary_names {
                for candidate in [dir.join(name), dir.join(format!("{name}.exe"))] {
                    if candidate.is_file() {
                        return Some(FoundEngine {
                            path: candidate,
                            version: None,
                            in_models_folder: false,
                        });
                    }
                }
            }
        }
    }
    None
}

pub fn find_in_dir(root: &Path, choice: &EngineChoice, models_dir: &Path, depth: u8) -> Option<FoundEngine> {
    let entries = std::fs::read_dir(root).ok()?;
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else { continue };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            dirs.push(path);
        } else if is_engine_file(&path, choice) {
            files.push(path);
        }
    }
    files.sort();
    if let Some(path) = files.pop() {
        let version = version_from_path(&path, models_dir, choice.id);
        let in_models_folder = path.starts_with(models_dir);
        return Some(FoundEngine {
            path,
            version,
            in_models_folder,
        });
    }
    if depth == 0 {
        return None;
    }
    dirs.sort();
    for dir in dirs.into_iter().rev() {
        if let Some(found) = find_in_dir(&dir, choice, models_dir, depth - 1) {
            return Some(found);
        }
    }
    None
}

fn version_from_path(path: &Path, models_dir: &Path, engine_id: &str) -> Option<String> {
    let root = engine_root(models_dir, engine_id);
    let rest = path.strip_prefix(&root).ok()?;
    let first = rest.components().next()?;
    let name = first.as_os_str().to_string_lossy().to_string();
    if first.as_os_str().is_empty() {
        None
    } else {
        Some(name)
    }
}

pub fn is_engine_file(path: &Path, choice: &EngineChoice) -> bool {
    if !path.is_file() {
        return false;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    choice.binary_names.iter().any(|wanted| {
        let wanted = wanted.to_ascii_lowercase();
        name == wanted || name == format!("{wanted}.exe")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_catalog_has_both_recommended_brains() {
        let main = model(DEFAULT_MAIN_BRAIN).unwrap();
        let bigger = model(DEFAULT_BIGGER_BRAIN).unwrap();
        assert_eq!(main.name, "LFM 3 1.7B");
        assert_eq!(bigger.name, "Gemma 4 12B");
        assert!(main.tag.contains("Recommended"));
        assert!(bigger.tag.contains("Recommended"));
        let main_quant = main.default_quant();
        assert_eq!(main_quant.quant, "Q8_0");
        assert_eq!(main_quant.file, "LFM3-1.7B-Q8_0.gguf");
        assert_eq!(main_quant.size_bytes, 1_846_238_496);
        assert_eq!(
            main_quant.sha256,
            Some("8f6b24182258205e9e01e21f1f24a1f208c1e8115578825d202ce39976af20b6")
        );
        assert_eq!(main.quants.len(), 5);
        assert_eq!(main.quant("q4_k_m").unwrap().size_bytes, 1_099_627_808);
        let bigger_quant = bigger.default_quant();
        assert_eq!(bigger_quant.quant, "Q4_K");
        assert_eq!(bigger_quant.size_bytes, 7_381_382_240);
        assert_eq!(
            bigger_quant.sha256,
            Some("8cfe39c96b966b2bc99d908315404914e9128fb35e134ca36f1a199507d6da6b")
        );
        assert_eq!(bigger.quants.len(), 1, "the 23.8 GB bf16 file is skipped");
        assert!(bigger_quant.note.contains("16 GB"));
        assert!(bigger_quant.note.contains("8 GB"));
        assert!(bigger_quant.size_bytes > main_quant.size_bytes);
        for choice in MODELS {
            assert!(!choice.quants.is_empty());
            assert_eq!(
                choice.quants.iter().filter(|quant| quant.recommended).count(),
                1,
                "{} needs one default quant",
                choice.id
            );
            for quant in choice.quants {
                assert!(quant.ram_gb > 0.0 && quant.vram_gb > 0.0);
                assert!(quant.ram_gb >= quant.size_bytes as f64 / 1e9);
                assert!(quant.url.starts_with("https://huggingface.co/"));
                assert!(quant.url.ends_with(quant.file));
                assert!(!quant.note.is_empty());
                let sha = quant.sha256.expect("published SHA-256");
                assert_eq!(sha.len(), 64);
                assert!(sha.bytes().all(|byte| byte.is_ascii_hexdigit()));
            }
            let mut names: Vec<&str> = choice.quants.iter().map(|quant| quant.quant).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), choice.quants.len(), "{} duplicate quants", choice.id);
        }
    }

    #[test]
    fn model_keywords_match_real_file_names() {
        let main = model("lfm3-1.7b").unwrap();
        assert!(model_matches(main, "LFM3-1.7B-Q4_K_M.gguf"));
        assert!(model_matches(main, "LFM3-1.7B-Q8_0.gguf"));
        let bigger = model("gemma4-12b").unwrap();
        assert!(model_matches(
            bigger,
            "Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-Q4_K.gguf"
        ));
        assert!(!model_matches(bigger, "gemma-3-4b.gguf"));
        assert_eq!(model_for_text("LFM 3 1.7B").unwrap().id, "lfm3-1.7b");
        assert_eq!(model_for_text("Gemma 4 12B").unwrap().id, "gemma4-12b");
        assert!(model_for_text("something else").is_none());
        assert_eq!(quant_for_file(main, "/models/LFM3-1.7B-Q8_0.gguf").unwrap().quant, "Q8_0");
        assert_eq!(quant_for_file(main, "LFM3-1.7B-Q4_K_M.gguf").unwrap().quant, "Q4_K_M");
        assert!(quant_for_file(main, "unknown.gguf").is_none());
        let (_, resolved) = resolve_quant("gemma4-12b", "Q8_0").unwrap();
        assert_eq!(resolved.quant, "Q4_K");
    }

    #[test]
    fn recommended_quant_uses_real_vram_and_never_marks_a_quant_that_does_not_fit() {
        const GIB: u64 = 1024 * 1024 * 1024;
        let lfm = model("lfm3-1.7b").unwrap();
        let (index, reason) = recommend_quant(lfm.quants, Some(16 * GIB)).unwrap();
        assert_eq!(lfm.quants[index].quant, "F16");
        assert_eq!(reason, "fits in 16 GB VRAM");
        let (index, reason) = recommend_quant(lfm.quants, Some(4 * GIB)).unwrap();
        assert_eq!(lfm.quants[index].quant, "Q8_0");
        assert_eq!(reason, "fits in 4 GB VRAM");
        assert!(lfm.quants[index].vram_gb <= 4.0);
        let (index, _) = recommend_quant(lfm.quants, Some(2 * GIB)).unwrap();
        assert_eq!(lfm.quants[index].quant, "Q4_K_M");
        assert!(recommend_quant(lfm.quants, Some(GIB)).is_none());
        assert!(recommend_quant(lfm.quants, Some(0)).is_none());
        assert!(recommend_quant(lfm.quants, None).is_none());
        let gemma = model("gemma4-12b").unwrap();
        assert!(recommend_quant(gemma.quants, Some(8 * GIB)).is_none());
        let (index, reason) = recommend_quant(gemma.quants, Some(16 * GIB)).unwrap();
        assert_eq!(gemma.quants[index].quant, "Q4_K");
        assert_eq!(reason, "fits in 16 GB VRAM");
    }

    #[test]
    fn safe_component_never_escapes_a_folder() {
        assert_eq!(safe_component("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_component("b13708"), "b13708");
        assert_eq!(safe_component(".."), "download");
        assert_eq!(safe_component("v0.2.42"), "v0.2.42");
    }

    #[test]
    fn engine_catalog_lists_llama_and_other_backends_with_github_sources() {
        let llama = engine("llama.cpp").unwrap();
        assert!(llama.managed_headless);
        assert_eq!(llama.repo, "ggml-org/llama.cpp");
        for choice in ENGINES {
            assert!(choice.repo.contains('/'));
            assert!(!choice.rules.is_empty());
            assert!(!choice.binary_names.is_empty());
            assert!(!choice.needs.is_empty(), "{} needs a note", choice.id);
        }
        assert!(engine("strata").is_some());
        assert!(engine("nope").is_none());
        assert!(engine("llama.cpp").unwrap().managed_headless);
        assert!(engine("strata").unwrap().managed_headless);
        assert!(engine("magnitude").unwrap().managed_headless);
        assert!(!engine("unsloth-studio").unwrap().managed_headless);
        assert!(engine("strata").unwrap().needs.contains("run config"));
        assert!(engine("magnitude").unwrap().needs.contains("models"));
    }

    #[test]
    fn magnitude_archive_is_the_complete_cli_package_in_cli_version_layout() {
        use crate::release::{candidate_assets, Asset};
        let magnitude = engine("magnitude").unwrap();
        let assets: Vec<Asset> = [
            "magnitude-cli-linux-x64-gnu.tar.gz",
            "magnitude-cli-only-linux-x64-gnu.tar.gz",
            "magnitude-desktop-windows-x64-0.3.52.exe",
        ]
        .iter()
        .map(|name| Asset {
            name: name.to_string(),
            size: 10,
            digest: None,
            browser_download_url: format!("https://github.com/example/{name}"),
        })
        .collect();
        let picked = candidate_assets(magnitude, &assets, &Platform { os: "linux", arch: "x86_64" });
        assert_eq!(picked[0].1.name, "magnitude-cli-only-linux-x64-gnu.tar.gz");
        assert_eq!(install_tag("magnitude", "@magnitudedev/cli@0.3.52"), "0.3.52");
        assert_eq!(install_tag("strata", "v0.2.42"), "v0.2.42");
        assert_eq!(
            engine_root(Path::new("/models"), "magnitude"),
            Path::new("/models/engines/magnitude/cli")
        );
    }

    #[test]
    fn find_model_file_sees_a_wrong_size_catalog_file_and_ignores_a_bad_header() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        let settings = crate::settings::JarvisSettings::defaults(models.clone());
        let choice = model(&settings.main_brain).unwrap();
        let file = models.join("LFM3-1.7B-Q4_K_M.gguf");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.resize(1024 + 2 * 32, 0x11);
        std::fs::write(&file, &bytes).unwrap();
        assert!(
            find_model_file(&settings, choice).is_some(),
            "Echo settings need to see a present but wrong-size model file"
        );
        std::fs::write(&file, b"not a model").unwrap();
        assert!(find_model_file(&settings, choice).is_none());
    }

    #[test]
    fn speech_catalog_has_five_options_with_pinned_files_and_nano_default() {
        assert_eq!(SPEECH_MODELS.len(), 5);
        let default = speech_model(DEFAULT_SPEECH_MODEL).unwrap();
        assert_eq!(default.name, "Cohere Transcribe 2 Nano");
        assert!(default.default && !default.included);
        assert_eq!(default.size_bytes, 527_797_280);
        assert_eq!(
            default.sha256,
            Some("2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89")
        );
        assert_eq!(SPEECH_MODELS.iter().filter(|choice| choice.default).count(), 1);
        for choice in SPEECH_MODELS {
            assert!(!choice.summary.is_empty());
            assert!(!choice.note.is_empty());
            assert!(choice.memory_gb > 0.0);
            if choice.included {
                assert_eq!(choice.id, "tinyasr");
                assert_eq!(choice.size_bytes, 0);
                assert!(choice.url.is_empty());
            } else {
                assert!(choice.url.starts_with("https://huggingface.co/handy-computer/"));
                assert!(choice.url.contains(choice.revision));
                assert!(choice.url.ends_with(choice.file));
                let sha = choice.sha256.unwrap();
                assert_eq!(sha.len(), 64);
                assert!(sha.bytes().all(|byte| byte.is_ascii_hexdigit()));
            }
        }
        let parakeet = speech_model("parakeet-ultra").unwrap();
        assert!(!parakeet.supports_language);
        assert!(!parakeet.supports_french);
        assert!(parakeet.note.contains("French"));
        assert!(speech_model("no-such-speech-model").is_none());
        assert_eq!(SILERO_VAD.size_bytes, 1_241_056);
        assert_eq!(SILERO_VAD.file, "silero-vad-v6.2-F32.gguf");
    }

    #[test]
    fn half_downloaded_speech_model_is_not_ready_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let choice = speech_model(DEFAULT_SPEECH_MODEL).unwrap();
        assert!(!speech_model_ready(&models, choice));
        assert!(speech_model_problem(&models, choice).is_none());
        let path = speech_model_path(&models, choice).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![0u8; 100]).unwrap();
        assert!(!speech_model_ready(&models, choice));
        assert!(speech_model_problem(&models, choice)
            .unwrap()
            .contains("incomplete or damaged"));
        let tiny = speech_model("tinyasr").unwrap();
        assert!(speech_model_ready(&models, tiny));
    }
}
