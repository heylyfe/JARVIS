//! What agents may see. A note is hidden when its path looks secret, it is
//! in the owner's exclude list, its front matter opts out, or its text
//! contains something that looks like a credential. Hidden notes behave as
//! if they did not exist: they never appear in search, lists or links.

use regex::RegexSet;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Folder names that are always hidden (compared case-insensitively).
const SECRET_FOLDERS: &[&str] = &["private", "secrets", ".secrets"];

/// File-name fragments that are always hidden (case-insensitive).
const SECRET_NAME_PARTS: &[&str] = &[
    "secret",
    "password",
    "passwd",
    "credential",
    "apikey",
    "api-key",
    "api_key",
    ".env",
    "recovery-code",
    "recovery code",
    "seed-phrase",
    "seed phrase",
    "2fa",
];

fn secret_patterns() -> &'static RegexSet {
    static SET: OnceLock<RegexSet> = OnceLock::new();
    SET.get_or_init(|| {
        RegexSet::new([
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
            r"\bAKIA[0-9A-Z]{16}\b",
            r"\b(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{30,}",
            r"\bgithub_pat_[A-Za-z0-9_]{30,}",
            r"\bsk-[A-Za-z0-9_\-]{20,}",
            r"\bxox[abprs]-[A-Za-z0-9-]{10,}",
            r"\bAIza[0-9A-Za-z_\-]{35}",
            // Also NAME_API_KEY=..., "password": "..." and **Password:** ...
            r#"(?i)(?:\b|_)(password|passwd|pwd|passphrase|mot de passe|mdp|api[_ -]?key|cl[eé] api|secret|token)["'*_`]*\s*[:=]\s*["'*_`]*\s*\S{8,}"#,
        ])
        .expect("secret patterns compile")
    })
}

/// Normalise an exclude entry to a lowercase `/`-separated prefix.
/// `./Folder`, `Folder/*` and `Folder/**` all mean `Folder`.
pub fn normalize_exclude(entry: &str) -> Option<String> {
    let entry = entry.trim().replace('\\', "/").to_lowercase();
    let mut parts: Vec<&str> = entry
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect();
    while matches!(parts.last(), Some(&("*" | "**"))) {
        parts.pop();
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Why this exclude entry could never hide anything, or None if it is fine.
pub fn exclude_problem(entry: &str) -> Option<String> {
    let bad = normalize_exclude(entry).is_none_or(|path| {
        path.contains([':', '*', '?']) || path.split('/').any(|part| part == "..")
    });
    bad.then(|| {
        format!(
            "exclude entry {entry:?} hides nothing: use a folder or note path inside the vault, like Journal or Journal/Day.md"
        )
    })
}

/// Path rules only (cheap, no file read).
pub fn path_hidden(rel_path: &str, exclude: &[String]) -> bool {
    let lower = rel_path.to_lowercase();
    let stem = lower
        .strip_suffix(".md")
        .or_else(|| lower.strip_suffix(".markdown"))
        .unwrap_or(&lower);
    for prefix in exclude {
        if lower == *prefix
            || stem == prefix
            || lower
                .strip_prefix(prefix.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return true;
        }
    }
    let mut parts: Vec<&str> = lower.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    if parts.iter().any(|dir| SECRET_FOLDERS.contains(dir)) {
        return true;
    }
    SECRET_NAME_PARTS.iter().any(|part| name.contains(part))
}

/// Front-matter opt-out: `private: true` or `ai: false`, in any case, with
/// YAML's other words for yes and no, with or without a trailing comment.
pub fn frontmatter_hidden(properties: &BTreeMap<String, String>) -> bool {
    properties.iter().any(|(key, value)| {
        let value = value.split(" #").next().unwrap_or_default();
        let value = value.trim().trim_matches(['"', '\'']).to_lowercase();
        match key.trim_matches(['"', '\'']).to_lowercase().as_str() {
            "private" => matches!(value.as_str(), "true" | "yes" | "on" | "y" | "1"),
            "ai" => matches!(value.as_str(), "false" | "no" | "off" | "n" | "0"),
            _ => false,
        }
    })
}

/// Text that looks like it contains a credential.
pub fn content_hidden(text: &str) -> bool {
    secret_patterns().is_match(text)
}
