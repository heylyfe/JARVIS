//! Stamps the About screen with the source commit and the release tag.
//! The package version is the source of truth: a release tag must be exactly
//! `v<crate version>`. Release builds set JARVIS_RELEASE (or run from a `v*`
//! tag); a local build reads an exact git tag or says it is not from a release.
//! Both values are only shown as text and are never used for update checks.

use std::process::Command;

const LOCAL_BUILD: &str = "local build (not from a release)";

fn short(value: &str) -> Option<String> {
    let text = value.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.chars().take(7).collect())
    }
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

fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    println!("cargo:rerun-if-env-changed=JARVIS_COMMIT");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=JARVIS_RELEASE");
    println!("cargo:rerun-if-env-changed=GITHUB_REF_NAME");
    let version = std::env::var("CARGO_PKG_VERSION")
        .expect("Cargo must provide CARGO_PKG_VERSION to the build script");
    let commit = std::env::var("JARVIS_COMMIT")
        .ok()
        .and_then(|value| short(&value))
        .or_else(|| std::env::var("GITHUB_SHA").ok().and_then(|value| short(&value)))
        .or_else(|| {
            let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()?;
            let output = Command::new("git")
                .args(["rev-parse", "--short=7", "HEAD"])
                .current_dir(manifest)
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            short(&String::from_utf8_lossy(&output.stdout))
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
            let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()?;
            let output = Command::new("git")
                .args(["describe", "--tags", "--exact-match", "HEAD"])
                .current_dir(manifest)
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            clean(String::from_utf8_lossy(&output.stdout).into_owned())
                .filter(|value| is_tag(value))
        });
    let release = match candidate {
        Some(tag) => {
            check_release_tag(&version, &tag);
            tag
        }
        None => LOCAL_BUILD.to_string(),
    };
    println!("cargo:rustc-env=JARVIS_RELEASE={release}");
}
