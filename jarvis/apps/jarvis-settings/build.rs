//! Stamps the About screen with the source commit and the release tag.
//! The package version is the source of truth: a release tag must be exactly
//! `v<crate version>`. Release builds set JARVIS_RELEASE (or run from a `v*`
//! tag); a local build reads an exact git tag or says it is not from a release.
//! Both values are only shown as text and are never used for update checks.

use std::path::PathBuf;
use std::process::Command;

const LOCAL_BUILD: &str = "local build (not from a release)";

/// Accepts a full or short git hash and returns the 7-character lowercase form.
fn short(value: &str) -> Option<String> {
    let text = value.trim();
    if !(7..=40).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(text.chars().take(7).collect::<String>().to_ascii_lowercase())
}

fn git(manifest: &str, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(manifest)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_dir(manifest: &str) -> Option<PathBuf> {
    let output = Command::new("git")
        .args(["rev-parse", "--absolute-git-dir"])
        .current_dir(manifest)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

fn check_release_tag(version: &str, release: &str) {
    let expected = format!("v{version}");
    if release != expected {
        panic!(
            "release {release} does not match crate version {version} (expected {expected}); \
             bump the crate version or use the matching tag"
        );
    }
}

/// Reads the package version from a Cargo.toml text.
fn manifest_version(text: &str) -> Option<String> {
    text.lines()
        .find(|line| line.starts_with("version = \""))
        .and_then(|line| line.split('"').nth(1))
        .map(str::to_string)
}

/// Every Jarvis app manifest and the zip READMEs must use the same version as
/// jarvis-settings. A manifest out of step fails the build, not just a test.
fn check_versions_match(manifest_dir: &str, version: &str) {
    let apps_dir = PathBuf::from(manifest_dir)
        .parent()
        .expect("jarvis-settings must sit in jarvis/apps")
        .to_path_buf();
    for app in ["jarvis-settings", "jarvis-window", "jarvis-host", "jarvis-pill"] {
        let manifest = apps_dir.join(app).join("Cargo.toml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        let text = std::fs::read_to_string(&manifest).unwrap_or_else(|error| {
            panic!("cannot read {}: {error}", manifest.display())
        });
        let found = manifest_version(&text)
            .unwrap_or_else(|| panic!("no package version in {}", manifest.display()));
        if found != version {
            panic!(
                "{app} Cargo.toml version {found} does not match jarvis-settings version {version}; \
                 bump every Jarvis app manifest together"
            );
        }
    }
    let repo_root = apps_dir
        .parent()
        .and_then(|path| path.parent())
        .expect("jarvis/apps must sit in the repository root")
        .to_path_buf();
    for readme in ["packaging/README-windows.txt", "packaging/README-linux.txt"] {
        let path = repo_root.join(readme);
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let first_line = text.lines().next().unwrap_or_default();
        let expected = format!("v{version}");
        if !first_line.contains(&expected) {
            panic!(
                "{readme} first line {first_line:?} does not name {expected}; \
                 update the zip README before building"
            );
        }
    }
    let readme = repo_root.join("README.md");
    println!("cargo:rerun-if-changed={}", readme.display());
    let text = std::fs::read_to_string(&readme)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", readme.display()));
    let expected = format!("Jarvis v{version}");
    if !text.contains(&expected) {
        panic!("README.md does not name {expected}; update it before building");
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    println!("cargo:rerun-if-env-changed=JARVIS_COMMIT");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=JARVIS_RELEASE");
    println!("cargo:rerun-if-env-changed=GITHUB_REF_NAME");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").ok();
    if let Some(manifest) = manifest.as_deref() {
        // Moving HEAD, fetching tags or packing refs changes what the stamp
        // would say, so let Cargo rerun this script for those files.
        if let Some(git_dir) = git_dir(manifest) {
            for name in ["HEAD", "packed-refs", "refs/tags"] {
                println!("cargo:rerun-if-changed={}", git_dir.join(name).display());
            }
        }
    }
    let version = std::env::var("CARGO_PKG_VERSION")
        .expect("Cargo must provide CARGO_PKG_VERSION to the build script");
    if let Some(manifest) = manifest.as_deref() {
        check_versions_match(manifest, &version);
    }
    let commit = std::env::var("JARVIS_COMMIT")
        .ok()
        .and_then(|value| short(&value))
        .or_else(|| std::env::var("GITHUB_SHA").ok().and_then(|value| short(&value)))
        .or_else(|| {
            let manifest = manifest.as_deref()?;
            git(manifest, &["rev-parse", "HEAD"]).and_then(|value| short(&value))
        })
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=JARVIS_COMMIT={commit}");

    let clean = |value: String| {
        let text = value.trim();
        (!text.is_empty()).then(|| text.to_string())
    };
    let is_tag = |value: &str| value.starts_with('v');
    let candidate = std::env::var("JARVIS_RELEASE")
        .ok()
        .and_then(clean)
        .or_else(|| {
            std::env::var("GITHUB_REF_NAME")
                .ok()
                .and_then(clean)
                .filter(|value| is_tag(value))
        })
        .or_else(|| {
            let manifest = manifest.as_deref()?;
            // Only a clean checkout may claim to be the release it sits on;
            // modified files make it a local build.
            let clean_tree = git(
                manifest,
                &["status", "--porcelain", "--untracked-files=no", "--", ":/"],
            )?
            .trim()
            .is_empty();
            if !clean_tree {
                return None;
            }
            git(manifest, &["describe", "--tags", "--exact-match", "HEAD"])
                .and_then(|value| clean(value))
                .filter(|value| is_tag(value))
        });
    let release = match candidate {
        Some(tag) => {
            check_release_tag(&version, &tag);
            if commit == "unknown" {
                panic!(
                    "release {tag} has no git commit; set JARVIS_COMMIT or GITHUB_SHA, \
                     or build from a git checkout"
                );
            }
            tag
        }
        None => LOCAL_BUILD.to_string(),
    };
    println!("cargo:rustc-env=JARVIS_RELEASE={release}");
}
