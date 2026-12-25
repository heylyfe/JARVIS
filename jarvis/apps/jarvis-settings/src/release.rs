//! GitHub release lookup, kept behind a trait so tests do not need the network.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::catalog::{AssetRule, EngineChoice, Platform};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub browser_download_url: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

pub trait ReleaseSource: Send + Sync {
    /// Releases of `owner/repo`, newest first (the GitHub API order).
    fn releases(&self, repo: &str) -> Result<Vec<Release>, String>;
}

/// Reads releases from the public GitHub API.
pub struct GitHubSource {
    agent: ureq::Agent,
}

impl GitHubSource {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .build();
        Self { agent }
    }
}

impl Default for GitHubSource {
    fn default() -> Self {
        Self::new()
    }
}

impl ReleaseSource for GitHubSource {
    fn releases(&self, repo: &str) -> Result<Vec<Release>, String> {
        let url = format!("https://api.github.com/repos/{repo}/releases?per_page=20");
        let response = self
            .agent
            .get(&url)
            .set(
                "User-Agent",
                concat!("jarvis-settings/", env!("CARGO_PKG_VERSION")),
            )
            .set("Accept", "application/vnd.github+json")
            .call()
            .map_err(|error| match error {
                ureq::Error::Status(code, _) => format!("GitHub answered HTTP {code} for {repo}."),
                other => format!("Could not reach GitHub for {repo}: {other}"),
            })?;
        response
            .into_json::<Vec<Release>>()
            .map_err(|error| format!("GitHub sent an unreadable release list for {repo}: {error}"))
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ReleaseVariant {
    pub asset_name: String,
    pub size: u64,
    pub label: String,
    pub url: String,
    pub digest: Option<String>,
    pub recommended: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineReleaseInfo {
    pub engine_id: String,
    pub engine_name: String,
    pub engine_role: String,
    pub repo: String,
    pub source_url: String,
    pub tag: String,
    pub release_name: String,
    pub published_at: Option<String>,
    pub variants: Vec<ReleaseVariant>,
    /// Newer releases that had no file for this PC (for example llama.cpp's
    /// notes-only release or daily builds without a matching binary).
    pub skipped_releases: usize,
    pub note: String,
}

fn rule_matches(rule: &AssetRule, asset_name_lower: &str) -> bool {
    let wanted = rule.contains.to_ascii_lowercase();
    asset_name_lower.contains(&wanted)
        && !rule
            .exclude
            .iter()
            .any(|word| asset_name_lower.contains(&word.to_ascii_lowercase()))
}

/// Chooses assets for this platform, in the order the engine's rules prefer.
pub fn candidate_assets<'a>(
    engine: &EngineChoice,
    assets: &'a [Asset],
    platform: &Platform,
) -> Vec<(String, &'a Asset)> {
    let mut out: Vec<(String, &'a Asset)> = Vec::new();
    for rule in engine.rules {
        if rule.os != platform.os || rule.arch != platform.arch {
            continue;
        }
        let mut matching: Vec<&Asset> = assets
            .iter()
            .filter(|asset| {
                let lower = asset.name.to_ascii_lowercase();
                !lower.ends_with(".sig")
                    && !lower.ends_with(".sha256")
                    && !asset.browser_download_url.is_empty()
                    && rule_matches(rule, &lower)
            })
            .collect();
        matching.sort_by(|a, b| a.name.cmp(&b.name));
        if let Some(asset) = matching.first() {
            if !out.iter().any(|(_, picked)| picked.name == asset.name) {
                out.push((rule.label.to_string(), asset));
            }
        }
    }
    out
}

/// Picks the newest GitHub release that has a suitable file for this PC.
/// Releases without a matching file (draft releases, notes-only releases)
/// are skipped so the pop-up always names a real, downloadable file.
pub fn resolve_engine_release(
    engine: &EngineChoice,
    releases: &[Release],
    platform: &Platform,
) -> Result<EngineReleaseInfo, String> {
    let mut skipped = 0usize;
    for release in releases {
        if release.draft {
            continue;
        }
        let candidates = candidate_assets(engine, &release.assets, platform);
        if candidates.is_empty() {
            skipped += 1;
            continue;
        }
        let variants: Vec<ReleaseVariant> = candidates
            .iter()
            .enumerate()
            .map(|(index, (label, asset))| ReleaseVariant {
                asset_name: asset.name.clone(),
                size: asset.size,
                label: label.clone(),
                url: asset.browser_download_url.clone(),
                digest: asset.digest.clone(),
                recommended: index == 0,
            })
            .collect();
        let source_url = release.html_url.clone().unwrap_or_else(|| {
            format!(
                "https://github.com/{}/releases/tag/{}",
                engine.repo, release.tag_name
            )
        });
        let mut note = engine.note.to_string();
        if skipped > 0 {
            note.push_str(&format!(
                " {} newer release{} had no file for this PC, so this is the newest one that does.",
                skipped,
                if skipped == 1 { "" } else { "s" }
            ));
        }
        return Ok(EngineReleaseInfo {
            engine_id: engine.id.to_string(),
            engine_name: engine.name.to_string(),
            engine_role: engine.role.to_string(),
            repo: engine.repo.to_string(),
            source_url,
            tag: release.tag_name.clone(),
            release_name: release.name.clone().unwrap_or_else(|| release.tag_name.clone()),
            published_at: release.published_at.clone(),
            variants,
            skipped_releases: skipped,
            note,
        });
    }
    Err(format!(
        "No {} download for {} in the latest {} GitHub release{} of {}.",
        engine.name,
        platform.label(),
        skipped,
        if skipped == 1 { "" } else { "s" },
        engine.repo
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{engine, Platform};

    fn asset(name: &str, size: u64) -> Asset {
        Asset {
            name: name.to_string(),
            size,
            digest: Some(format!("sha256:{:064x}", size)),
            browser_download_url: format!("https://github.com/example/releases/download/tag/{name}"),
        }
    }

    fn release(tag: &str, assets: Vec<Asset>) -> Release {
        Release {
            tag_name: tag.to_string(),
            name: Some(tag.to_string()),
            draft: false,
            prerelease: false,
            html_url: None,
            published_at: None,
            assets,
        }
    }

    #[test]
    fn llama_skips_notes_only_release_and_prefers_vulkan() {
        let releases = vec![
            release("v1.2.0", vec![asset("nightly-tag.txt", 12)]),
            release(
                "b13708",
                vec![
                    asset("cudart-llama-b13708-bin-ubuntu-cuda-12.8-x64.tar.gz", 594_379_724),
                    asset("llama-b13708-bin-ubuntu-x64.tar.gz", 24_832_111),
                    asset("llama-b13708-bin-ubuntu-vulkan-x64.tar.gz", 29_523_757),
                    asset("llama-b13708-bin-win-cpu-x64.zip", 27_791_800),
                    asset("llama-b13708-bin-win-vulkan-x64.zip", 31_191_653),
                    asset("llama-b13708-bin-ubuntu-vulkan-x64.tar.gz.sig", 400),
                ],
            ),
        ];
        let platform = Platform { os: "linux", arch: "x86_64" };
        let info = resolve_engine_release(engine("llama.cpp").unwrap(), &releases, &platform).unwrap();
        assert_eq!(info.tag, "b13708");
        assert_eq!(info.skipped_releases, 1);
        assert_eq!(info.variants.len(), 2);
        assert_eq!(info.variants[0].asset_name, "llama-b13708-bin-ubuntu-vulkan-x64.tar.gz");
        assert!(info.variants[0].recommended);
        assert_eq!(info.variants[0].label, "Vulkan (recommended)");
        assert_eq!(info.variants[1].asset_name, "llama-b13708-bin-ubuntu-x64.tar.gz");
        assert_eq!(info.variants[1].label, "CPU");
        assert_eq!(info.source_url, "https://github.com/ggml-org/llama.cpp/releases/tag/b13708");
        assert!(info.note.contains("newer release"));

        let win = Platform { os: "windows", arch: "x86_64" };
        let info = resolve_engine_release(engine("llama.cpp").unwrap(), &releases, &win).unwrap();
        let names: Vec<&str> = info.variants.iter().map(|v| v.asset_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "llama-b13708-bin-win-vulkan-x64.zip",
                "llama-b13708-bin-win-cpu-x64.zip"
            ]
        );
    }

    #[test]
    fn strata_picks_the_headless_control_package_not_cuda() {
        let releases = vec![release(
            "v0.2.42",
            vec![
                asset("strata-engine-0.1.94-linux-x86_64-cuda-cuda12.tar.gz", 932_841_966),
                asset("strata-control-0.1.94-linux-x86_64.tar.gz", 97_181_486),
                asset("strata-control-0.1.94-linux-x86_64.tar.gz.sig", 400),
                asset("strata-control-0.1.94-windows-x86_64.zip", 65_528_637),
                asset("Strata-0.2.42-linux-x86_64.AppImage", 299_260_408),
            ],
        )];
        let linux = resolve_engine_release(
            engine("strata").unwrap(),
            &releases,
            &Platform { os: "linux", arch: "x86_64" },
        )
        .unwrap();
        assert_eq!(linux.variants.len(), 1);
        assert_eq!(linux.variants[0].asset_name, "strata-control-0.1.94-linux-x86_64.tar.gz");
        let win = resolve_engine_release(
            engine("strata").unwrap(),
            &releases,
            &Platform { os: "windows", arch: "x86_64" },
        )
        .unwrap();
        assert_eq!(win.variants[0].asset_name, "strata-control-0.1.94-windows-x86_64.zip");
    }

    #[test]
    fn magnitude_and_unsloth_pick_their_windows_packages() {
        let win = Platform { os: "windows", arch: "x86_64" };
        let magnitude = vec![release(
            "@magnitudedev/cli@0.3.53",
            vec![
                asset("magnitude-cli-linux-x64-gnu.tar.gz", 10),
                asset("magnitude-cli-only-windows-x64-msvc.tar.gz", 170_609_505),
                asset("magnitude-desktop-windows-x64.exe", 20),
            ],
        )];
        let info = resolve_engine_release(engine("magnitude").unwrap(), &magnitude, &win).unwrap();
        assert_eq!(info.variants.len(), 1);
        assert_eq!(
            info.variants[0].asset_name,
            "magnitude-cli-only-windows-x64-msvc.tar.gz"
        );
        assert_eq!(info.tag, "@magnitudedev/cli@0.3.53");

        let unsloth = vec![release(
            "v0.1.942-beta",
            vec![
                asset("Unsloth-Desktop-Linux.AppImage", 10),
                asset("Unsloth-Desktop-Windows-x64.exe", 20),
                asset("Unsloth-Desktop-Windows-ARM64.exe", 30),
            ],
        )];
        let info =
            resolve_engine_release(engine("unsloth-studio").unwrap(), &unsloth, &win).unwrap();
        assert_eq!(info.variants[0].asset_name, "Unsloth-Desktop-Windows-x64.exe");
        let arm = Platform { os: "windows", arch: "aarch64" };
        let info =
            resolve_engine_release(engine("unsloth-studio").unwrap(), &unsloth, &arm).unwrap();
        assert_eq!(info.variants[0].asset_name, "Unsloth-Desktop-Windows-ARM64.exe");
    }

    #[test]
    fn no_matching_asset_is_an_explicit_error() {
        let releases = vec![release("v1", vec![asset("something-else.zip", 10)])];
        let error = resolve_engine_release(
            engine("llama.cpp").unwrap(),
            &releases,
            &Platform { os: "linux", arch: "x86_64" },
        )
        .unwrap_err();
        assert!(error.contains("No llama.cpp download for linux-x86_64"), "{error}");
    }

    #[test]
    fn draft_releases_are_ignored() {
        let mut draft = release("b2", vec![asset("llama-b2-bin-ubuntu-x64.tar.gz", 1)]);
        draft.draft = true;
        let releases = vec![
            draft,
            release("b1", vec![asset("llama-b1-bin-ubuntu-x64.tar.gz", 2)]),
        ];
        let info = resolve_engine_release(
            engine("llama.cpp").unwrap(),
            &releases,
            &Platform { os: "linux", arch: "x86_64" },
        )
        .unwrap();
        assert_eq!(info.tag, "b1");
        assert_eq!(info.skipped_releases, 0);
    }
}
