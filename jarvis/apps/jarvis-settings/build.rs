//! Stamps the About screen with the source commit. CI sets GITHUB_SHA (or
//! JARVIS_COMMIT); a local build reads the short git hash. The commit is only
//! shown as text and is never used for update checks.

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
}
