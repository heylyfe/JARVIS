//! Checks GitHub for the latest Jarvis release. This only compares versions and
//! returns a link; Jarvis never downloads or installs an update by itself.

use std::cmp::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const REPO: &str = "heylyfe/JARVIS";
pub const RELEASES_URL: &str = "https://github.com/heylyfe/JARVIS/releases";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct LatestRelease {
    pub tag_name: String,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
}

pub trait UpdateSource: Send + Sync {
    /// Latest published release of Jarvis.
    fn latest(&self) -> Result<LatestRelease, String>;
}

/// Reads the latest release from the public GitHub API.
pub struct GitHubUpdateSource {
    agent: ureq::Agent,
}

impl GitHubUpdateSource {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .build();
        Self { agent }
    }
}

impl Default for GitHubUpdateSource {
    fn default() -> Self {
        Self::new()
    }
}

impl UpdateSource for GitHubUpdateSource {
    fn latest(&self) -> Result<LatestRelease, String> {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        let response = self
            .agent
            .get(&url)
            .set("User-Agent", concat!("jarvis-settings/", env!("CARGO_PKG_VERSION")))
            .set("Accept", "application/vnd.github+json")
            .call()
            .map_err(|error| match error {
                ureq::Error::Status(code, _) => {
                    format!("GitHub answered HTTP {code} while checking for updates.")
                }
                other => format!("Could not reach GitHub to check for updates: {other}"),
            })?;
        response
            .into_json::<LatestRelease>()
            .map_err(|error| format!("GitHub sent an unreadable release: {error}"))
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_tag: String,
    pub latest_version: String,
    pub update_available: bool,
    /// Release page with the download files. An update is never installed
    /// automatically; the user opens this link.
    pub download_url: String,
    pub release_url: String,
    pub published_at: Option<String>,
    pub note: String,
}

/// Parses `v1.2.3`, `1.2.3` or `v0.2` into numbers. Prerelease/build suffixes
/// are ignored for ordering.
pub fn parse_version_tag(text: &str) -> Option<(u64, u64, u64)> {
    let trimmed = text.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn compare_versions(current: &str, latest: &str) -> Ordering {
    match (parse_version_tag(current), parse_version_tag(latest)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => current.trim().cmp(latest.trim()),
    }
}

/// Compares the running version with the latest GitHub release and returns a
/// download link. No download happens here.
pub fn check_update(source: &dyn UpdateSource, current_version: &str) -> Result<UpdateInfo, String> {
    let release = source.latest()?;
    let tag = release.tag_name.trim().to_string();
    if tag.is_empty() {
        return Err("GitHub returned a release with no tag name.".to_string());
    }
    let Some(latest_version) = parse_version_tag(&tag) else {
        return Err(format!("The latest release tag {tag:?} is not a version number."));
    };
    let latest_version_text = format!("{}.{}.{}", latest_version.0, latest_version.1, latest_version.2);
    let current_parsed = parse_version_tag(current_version);
    let update_available = match current_parsed {
        Some(current) => latest_version > current,
        None => {
            let normalized_current = current_version.trim().trim_start_matches(['v', 'V']);
            normalized_current != latest_version_text
        }
    };
    let release_url = release
        .html_url
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| format!("https://github.com/{REPO}/releases/tag/{tag}"));
    let note = if update_available {
        format!(
            "Version {} is available. Jarvis does not update itself; open the release page to download it.",
            latest_version_text
        )
    } else {
        format!("You are on the latest version ({}).", current_version)
    };
    Ok(UpdateInfo {
        current_version: current_version.to_string(),
        latest_tag: tag,
        latest_version: latest_version_text,
        update_available,
        download_url: release_url.clone(),
        release_url,
        published_at: release.published_at,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeUpdates {
        release: Result<LatestRelease, String>,
    }

    impl UpdateSource for FakeUpdates {
        fn latest(&self) -> Result<LatestRelease, String> {
            self.release.clone()
        }
    }

    fn release(tag: &str) -> LatestRelease {
        LatestRelease {
            tag_name: tag.to_string(),
            html_url: Some(format!("https://github.com/heylyfe/JARVIS/releases/tag/{tag}")),
            published_at: Some("2026-12-25T00:00:00Z".to_string()),
        }
    }

    #[test]
    fn compares_version_tags_with_or_without_a_v_prefix() {
        assert_eq!(compare_versions("0.1.0", "v0.1.0"), Ordering::Equal);
        assert_eq!(compare_versions("0.1.0", "v0.2.0"), Ordering::Less);
        assert_eq!(compare_versions("1.0.0", "v0.9.9"), Ordering::Greater);
        assert_eq!(parse_version_tag("v1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_version_tag("v0.2"), Some((0, 2, 0)));
        assert_eq!(parse_version_tag("nightly"), None);
    }

    #[test]
    fn newer_release_offers_the_release_page_and_never_auto_updates() {
        let source = FakeUpdates { release: Ok(release("v9.9.9")) };
        let info = check_update(&source, "0.1.0").unwrap();
        assert!(info.update_available);
        assert_eq!(info.latest_version, "9.9.9");
        assert_eq!(info.latest_tag, "v9.9.9");
        assert_eq!(
            info.download_url,
            "https://github.com/heylyfe/JARVIS/releases/tag/v9.9.9"
        );
        assert!(info.note.contains("does not update itself"), "{}", info.note);
    }

    #[test]
    fn same_or_newer_running_version_reports_up_to_date() {
        let same = FakeUpdates { release: Ok(release("v0.1.0")) };
        let info = check_update(&same, "0.1.0").unwrap();
        assert!(!info.update_available);
        assert!(info.note.contains("latest version"), "{}", info.note);

        let older = FakeUpdates { release: Ok(release("v0.1.0")) };
        let info = check_update(&older, "0.2.0").unwrap();
        assert!(!info.update_available);
    }

    #[test]
    fn network_or_bad_tag_errors_are_clear() {
        let offline = FakeUpdates { release: Err("Could not reach GitHub".to_string()) };
        let error = check_update(&offline, "0.1.0").unwrap_err();
        assert!(error.contains("reach GitHub"), "{error}");

        let bad = FakeUpdates { release: Ok(release("nightly")) };
        let error = check_update(&bad, "0.1.0").unwrap_err();
        assert!(error.contains("not a version"), "{error}");
    }
}
