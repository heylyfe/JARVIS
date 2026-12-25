//! Front-matter properties and tags (a documented YAML subset).
//!
//! Supported: a `---` block at the very start of the file with `key: value`
//! scalars, inline lists (`tags: [a, b]`) and block lists (`key:` followed
//! by indented `- item` lines). Values may be single- or double-quoted.
//! Anything else is kept raw and ignored by the parser; unknown YAML never
//! crashes or rewrites the file.

use std::collections::BTreeMap;

/// Parsed front-matter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontMatter {
    pub properties: BTreeMap<String, String>,
    pub tags: Vec<String>,
    pub raw: String,
}

/// Parse front-matter at the start of `text`. Returns the parsed block and
/// the byte offset where the body begins.
pub fn parse_frontmatter(text: &str) -> Option<(FrontMatter, usize)> {
    let mut offset = 0usize;
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    offset += first.len();
    // Notepad and other Windows editors may put a byte order mark first.
    if first.trim_start_matches('\u{feff}').trim() != "---" {
        return None;
    }
    let mut raw = String::from(first);
    let mut properties: BTreeMap<String, String> = BTreeMap::new();
    let tags: Vec<String> = Vec::new();
    let mut current_key: Option<String> = None;
    for line in lines.by_ref() {
        offset += line.len();
        let stripped = line.trim_end_matches(['\r', '\n']);
        if stripped.trim() == "---" {
            raw.push_str(line);
            let mut fm = FrontMatter {
                properties,
                tags,
                raw,
            };
            // A `tags` property (inline or block list) feeds the tag set.
            if let Some(value) = fm.properties.remove("tags") {
                fm.tags.extend(split_list(&value));
            }
            fm.tags = dedup(fm.tags);
            return Some((fm, offset));
        }
        raw.push_str(line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some(key) = &current_key {
                let item = unquote(item.trim()).to_string();
                properties
                    .entry(key.clone())
                    .and_modify(|existing| {
                        if !existing.is_empty() {
                            existing.push_str(", ");
                        }
                        existing.push_str(&item);
                    })
                    .or_insert(item);
            }
            continue;
        }
        match stripped.split_once(':') {
            Some((key, value)) => {
                let key = key.trim().to_string();
                let value = value.trim();
                current_key = Some(key.clone());
                if value.is_empty() {
                    properties.insert(key, String::new());
                } else {
                    properties.insert(key, unquote(value).to_string());
                    current_key = None;
                }
            }
            None => {
                current_key = None;
            }
        }
    }
    None
}

fn split_list(value: &str) -> Vec<String> {
    let value = value.trim();
    if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        inner
            .split(',')
            .map(|s| unquote(s.trim()).to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        value
            .split(',')
            .map(|s| unquote(s.trim()).to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2 {
        let bytes = s.as_bytes();
        if (bytes[0] == b'"' && bytes[s.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[s.len() - 1] == b'\'')
        {
            return &s[1..s.len() - 1];
        }
    }
    s
}

fn dedup(tags: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for tag in tags {
        let key = tag.to_lowercase();
        if seen.insert(key) {
            out.push(tag);
        }
    }
    out
}

/// Parse inline `#tag` occurrences outside fenced code and inline code.
/// Tags are `#` followed by letters, digits, `-`, `_` or `/`, and must not
/// be preceded by an alphanumeric character.
pub fn parse_inline_tags(text: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut offset = 0usize;
    let mut in_fence = false;
    for line in text.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                i = skip_code(bytes, i);
                continue;
            }
            if bytes[i] == b'#' {
                let prev_ok = i == 0 || !is_tag_char(bytes[i - 1]);
                if prev_ok {
                    let start = i + 1;
                    let mut end = start;
                    while end < bytes.len() && is_tag_char(bytes[end]) {
                        end += 1;
                    }
                    if end > start {
                        tags.push(line[start..end].to_string());
                        i = end;
                        continue;
                    }
                }
            }
            i += 1;
        }
        let _ = line_start;
    }
    dedup(tags)
}

fn is_tag_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'/'
}

fn skip_code(bytes: &[u8], start: usize) -> usize {
    let mut n = 1usize;
    while start + n < bytes.len() && bytes[start + n] == b'`' {
        n += 1;
    }
    let mut j = start + n;
    while j < bytes.len() {
        if bytes[j] == b'`' {
            let mut m = 1usize;
            while j + m < bytes.len() && bytes[j + m] == b'`' {
                m += 1;
            }
            if m >= n {
                return j + m;
            }
            j += m;
        } else {
            j += 1;
        }
    }
    bytes.len()
}
