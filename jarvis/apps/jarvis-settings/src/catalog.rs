//! The brains and engines Jarvis offers, and how each engine's GitHub release
//! maps to a download for the current platform.

use serde::Serialize;
use std::path::{Path, PathBuf};

use crate::scanner::{self, ScanFinding};
use crate::settings::JarvisSettings;

pub const DEFAULT_MAIN_BRAIN: &str = "lfm3-1.7b";
pub const DEFAULT_BIGGER_BRAIN: &str = "gemma4-12b";

/// A stable direct Hugging Face file for a catalog model. Every field was
/// checked against the Hugging Face model tree: exact byte size and the
/// published SHA-256 (LFS oid).
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ModelDownload {
    pub repo: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub size_bytes: u64,
    pub sha256: Option<&'static str>,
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
    pub quant: &'static str,
    pub size_bytes: u64,
    pub ram_gb: f64,
    pub vram_gb: f64,
    pub license: &'static str,
    pub source_url: &'static str,
    pub summary: &'static str,
    /// Lower-case words to look for in a model file name. A `+` joins words
    /// that must all be present (`gemma+12b`).
    pub match_keywords: &'static [&'static str],
    /// Stable direct GGUF download, or `None` when the source has none.
    pub download: Option<ModelDownload>,
}

pub const MODELS: &[ModelChoice] = &[
    ModelChoice {
        id: "lfm3-1.7b",
        name: "LFM 3 1.7B",
        maker: "Liquid AI",
        slot: "main",
        tag: "Recommended main brain",
        params: "1.7B",
        quant: "Q4_K_M",
        size_bytes: 1_099_627_808,
        ram_gb: 1.5,
        vram_gb: 2.0,
        license: "LFM Open License 1.0",
        source_url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF",
        summary: "Small, fast main brain. Quick commands and short spoken replies.",
        match_keywords: &["lfm3", "lfm-3", "lfm+1.7b"],
        download: Some(ModelDownload {
            repo: "LiquidAI/LFM3-1.7B-GGUF",
            file: "LFM3-1.7B-Q4_K_M.gguf",
            url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/main/LFM3-1.7B-Q4_K_M.gguf",
            size_bytes: 1_099_627_808,
            sha256: Some("3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4"),
        }),
    },
    ModelChoice {
        id: "gemma4-12b",
        name: "Gemma 4 12B",
        maker: "Google",
        slot: "bigger",
        tag: "Recommended bigger brain",
        params: "12B",
        quant: "Q4_K",
        size_bytes: 7_381_382_240,
        ram_gb: 9.0,
        vram_gb: 9.0,
        license: "Gemma 4 terms (tested file: Apache-2.0)",
        source_url: "https://huggingface.co/huihui-ai/Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-GGUF",
        summary: "Bigger, better brain for long or hard requests. The tested Q4_K file is about 7.4 GB.",
        match_keywords: &["gemma+12b"],
        download: Some(ModelDownload {
            repo: "huihui-ai/Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-GGUF",
            file: "Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-Q4_K.gguf",
            url: "https://huggingface.co/huihui-ai/Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-GGUF/resolve/main/Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-Q4_K.gguf",
            size_bytes: 7_381_382_240,
            sha256: Some("8cfe39c96b966b2bc99d908315404914e9128fb35e134ca36f1a199507d6da6b"),
        }),
    },
    ModelChoice {
        id: "qwen3-1.7b",
        name: "Qwen3 1.7B",
        maker: "Qwen",
        slot: "other",
        tag: "",
        params: "1.7B",
        quant: "Q4_K_M",
        size_bytes: 1_107_409_472,
        ram_gb: 1.5,
        vram_gb: 2.0,
        license: "Apache-2.0",
        source_url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF",
        summary: "Strong small all-rounder; good at structured commands and a free fallback.",
        match_keywords: &["qwen3+1.7b", "qwen-3-1.7b"],
        download: Some(ModelDownload {
            repo: "unsloth/Qwen3-1.7B-GGUF",
            file: "Qwen3-1.7B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf",
            size_bytes: 1_107_409_472,
            sha256: Some("b139949c5bd74937ad8ed8c8cf3d9ffb1e99c866c823204dc42c0d91fa181897"),
        }),
    },
    ModelChoice {
        id: "granite-4.0-1b",
        name: "Granite 4.0 1B",
        maker: "IBM",
        slot: "other",
        tag: "",
        params: "1B",
        quant: "Q4_K_M",
        size_bytes: 1_023_645_440,
        ram_gb: 1.2,
        vram_gb: 1.5,
        license: "Apache-2.0",
        source_url: "https://huggingface.co/ibm-granite/granite-4.0-1b-GGUF",
        summary: "Permissive enterprise model; steady at tool calls with a small memory footprint.",
        match_keywords: &["granite+1b", "granite-4.0-1b"],
        download: Some(ModelDownload {
            repo: "ibm-granite/granite-4.0-1b-GGUF",
            file: "granite-4.0-1b-Q4_K_M.gguf",
            url: "https://huggingface.co/ibm-granite/granite-4.0-1b-GGUF/resolve/main/granite-4.0-1b-Q4_K_M.gguf",
            size_bytes: 1_023_645_440,
            sha256: Some("22ec0f9cc99a90185312de3c882c84e7bd6789bdd050389844380a01a831d7f1"),
        }),
    },
    ModelChoice {
        id: "smollm2-1.7b",
        name: "SmolLM2 1.7B Instruct",
        maker: "Hugging Face",
        slot: "other",
        tag: "",
        params: "1.7B",
        quant: "Q4_K_M",
        size_bytes: 1_055_609_536,
        ram_gb: 1.5,
        vram_gb: 2.0,
        license: "Apache-2.0",
        source_url: "https://huggingface.co/HuggingFaceTB/SmolLM2-1.7B-Instruct-GGUF",
        summary: "Tiny general model; a good fallback when memory is tight.",
        match_keywords: &["smollm2"],
        download: Some(ModelDownload {
            repo: "HuggingFaceTB/SmolLM2-1.7B-Instruct-GGUF",
            file: "smollm2-1.7b-instruct-q4_k_m.gguf",
            url: "https://huggingface.co/HuggingFaceTB/SmolLM2-1.7B-Instruct-GGUF/resolve/main/smollm2-1.7b-instruct-q4_k_m.gguf",
            size_bytes: 1_055_609_536,
            sha256: Some("decd2598bc2c8ed08c19adc3c8fdd461ee19ed5708679d1c54ef54a5a30d4f33"),
        }),
    },
    ModelChoice {
        id: "qwen3-0.6b",
        name: "Qwen3 0.6B",
        maker: "Qwen",
        slot: "other",
        tag: "",
        params: "0.6B",
        quant: "Q4_K_M",
        size_bytes: 396_705_472,
        ram_gb: 0.8,
        vram_gb: 1.0,
        license: "Apache-2.0",
        source_url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF",
        summary: "Lightest option; the fastest replies, with less accuracy on hard requests.",
        match_keywords: &["qwen3+0.6b", "qwen-3-0.6b"],
        download: Some(ModelDownload {
            repo: "unsloth/Qwen3-0.6B-GGUF",
            file: "Qwen3-0.6B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B-Q4_K_M.gguf",
            size_bytes: 396_705_472,
            sha256: Some("ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a"),
        }),
    },
];

pub fn model(id: &str) -> Option<&'static ModelChoice> {
    MODELS.iter().find(|choice| choice.id == id)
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
pub fn detect_model(
    settings: &JarvisSettings,
    choice: &ModelChoice,
    folder_findings: &[ScanFinding],
) -> Option<(PathBuf, bool, u64)> {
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

/// Finds the model file for a brain in the current models folder and imports.
pub fn find_model_file(settings: &JarvisSettings, choice: &ModelChoice) -> Option<PathBuf> {
    let folder = scanner::scan_models_folder(
        &settings.models_dir,
        &settings.imported_models,
        &settings.models_dir,
    );
    let findings = folder.map(|report| report.findings).unwrap_or_default();
    detect_model(settings, choice, &findings).map(|(path, _, _)| path)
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
        assert!(bigger.size_bytes > main.size_bytes);
        assert!(bigger.ram_gb >= bigger.size_bytes as f64 / 1e9);
        for choice in MODELS {
            assert!(choice.ram_gb > 0.0 && choice.vram_gb > 0.0);
            assert!(choice.source_url.starts_with("https://"));
            assert!(!choice.license.is_empty());
            let download = choice.download.expect("verified direct download");
            assert!(download.url.starts_with("https://huggingface.co/"));
            assert!(download.url.ends_with(download.file));
            assert_eq!(download.size_bytes, choice.size_bytes);
            let sha = download.sha256.expect("published SHA-256");
            assert_eq!(sha.len(), 64);
            assert!(sha.bytes().all(|byte| byte.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn model_keywords_match_real_file_names() {
        let main = model("lfm3-1.7b").unwrap();
        assert!(model_matches(main, "LFM3-1.7B-Q4_K_M.gguf"));
        let bigger = model("gemma4-12b").unwrap();
        assert!(model_matches(
            bigger,
            "Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-Q4_K.gguf"
        ));
        assert!(!model_matches(bigger, "gemma-3-4b.gguf"));
        assert_eq!(model_for_text("LFM 3 1.7B").unwrap().id, "lfm3-1.7b");
        assert_eq!(model_for_text("Gemma 4 12B").unwrap().id, "gemma4-12b");
        assert!(model_for_text("something else").is_none());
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
        }
        assert!(engine("strata").is_some());
        assert!(engine("nope").is_none());
        assert!(engine("llama.cpp").unwrap().managed_headless);
        assert!(engine("strata").unwrap().managed_headless);
        assert!(engine("magnitude").unwrap().managed_headless);
        assert!(!engine("unsloth-studio").unwrap().managed_headless);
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
}
