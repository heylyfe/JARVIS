//! Stamps the About screen with the source commit and the release tag.
//! Release builds set JARVIS_RELEASE (or run from a `v*` tag); a local build
//! reads an exact git tag or says it is not from a release. Both values are
//! only shown as text and are never used for update checks.

use std::process::Command;

fn short(value: &str) -> Option<String> {
    let text = value.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.chars().take(7).collect())
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=JARVIS_COMMIT");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=JARVIS_RELEASE");
    println!("cargo:rerun-if-env-changed=GITHUB_REF_NAME");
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
    let release = std::env::var("JARVIS_RELEASE")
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
        })
        .unwrap_or_else(|| "local build (not from a release)".to_string());
    println!("cargo:rustc-env=JARVIS_RELEASE={release}");
}
