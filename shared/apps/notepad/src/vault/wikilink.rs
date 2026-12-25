//! `[[wikilink]]` parsing and rename-safe rewriting.
//!
//! Links are `[[target]]`, `[[target|alias]]`, `[[target#heading]]` and
//! embeds `![[target]]`. Parsing skips fenced code blocks and inline code
//! spans. Rewriting for a rename touches only the target text of links that
//! resolve to the renamed note; aliases and `#heading` suffixes are
//! preserved, and every edit is reported as a [`LinkEdit`] so the caller
//! can show a preview before applying anything.

/// A wikilink with byte offsets into the source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiLink {
    /// Byte offset of the opening `[[` (or `![[`).
    pub start: usize,
    /// Byte offset just past the closing `]]`.
    pub end: usize,
    /// Raw target as written, including any `#heading` suffix.
    pub target: String,
    pub alias: Option<String>,
    pub embed: bool,
}

impl WikiLink {
    /// The target without any `#heading` suffix.
    pub fn target_base(&self) -> &str {
        match self.target.find('#') {
            Some(p) => &self.target[..p],
            None => &self.target,
        }
    }

    /// Byte range of the target text inside the source.
    pub fn target_range(&self) -> (usize, usize) {
        let open = if self.embed { 3 } else { 2 };
        let start = self.start + open;
        (start, start + self.target.len())
    }
}

/// One link-target replacement, as byte ranges into the original text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkEdit {
    pub start: usize,
    pub end: usize,
    pub old: String,
    pub new: String,
}

/// Parse all wikilinks in a Markdown text, skipping fenced code blocks and
/// inline code spans. Links must close on the same line.
pub fn parse_wikilinks(text: &str) -> Vec<WikiLink> {
    let mut links = Vec::new();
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
        parse_line_links(line, line_start, &mut links);
    }
    links
}

fn parse_line_links(line: &str, base: usize, out: &mut Vec<WikiLink>) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            i = skip_inline_code(bytes, i);
            continue;
        }
        let embed =
            bytes[i] == b'!' && i + 2 < bytes.len() && bytes[i + 1] == b'[' && bytes[i + 2] == b'[';
        let plain = bytes[i] == b'[' && i + 1 < bytes.len() && bytes[i + 1] == b'[';
        if embed || plain {
            let open = if embed { 3 } else { 2 };
            if let Some(close) = find_subslice(&bytes[i + open..], b"]]") {
                let inner_start = i + open;
                let inner_end = inner_start + close;
                let inner = &line[inner_start..inner_end];
                let (target, alias) = match inner.find('|') {
                    Some(p) => (&inner[..p], Some(inner[p + 1..].to_string())),
                    None => (inner, None),
                };
                if !target.is_empty() {
                    out.push(WikiLink {
                        start: base + i,
                        end: base + inner_end + 2,
                        target: target.to_string(),
                        alias,
                        embed,
                    });
                }
                i = inner_end + 2;
                continue;
            }
        }
        i += 1;
    }
}

fn skip_inline_code(bytes: &[u8], start: usize) -> usize {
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

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Rewrite links that point at `from` so they point at `to`. Matching is
/// case-insensitive on the target base (before any `#heading`). Returns the
/// new text and the individual edits (for preview and verification).
pub fn rewrite_links(text: &str, from: &str, to: &str) -> (String, Vec<LinkEdit>) {
    rewrite_links_matching(text, &[from.to_lowercase()], to)
}

/// Rewrite links whose lowercased target base is in `from_keys`.
pub fn rewrite_links_matching(
    text: &str,
    from_keys: &[String],
    to: &str,
) -> (String, Vec<LinkEdit>) {
    let links = parse_wikilinks(text);
    let mut edits = Vec::new();
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for link in links {
        let base = link.target_base().to_lowercase();
        if !from_keys.contains(&base) {
            continue;
        }
        let (target_start, target_end) = link.target_range();
        let suffix = &link.target[link.target_base().len()..];
        let new_target = format!("{to}{suffix}");
        if new_target == link.target {
            continue; // no-op rewrite (e.g. move within the same stem)
        }
        edits.push(LinkEdit {
            start: target_start,
            end: target_end,
            old: link.target.clone(),
            new: new_target.clone(),
        });
        out.push_str(&text[last..target_start]);
        out.push_str(&new_target);
        last = target_end;
    }
    out.push_str(&text[last..]);
    (out, edits)
}

/// Apply previously computed edits to a text, verifying each edit still
/// matches its `old` text. Returns `None` when the text changed underneath
/// (the caller must not clobber it).
pub fn apply_link_edits(text: &str, edits: &[LinkEdit]) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for edit in edits {
        if edit.start < last || edit.end > text.len() {
            return None;
        }
        if &text[edit.start..edit.end] != edit.old.as_str() {
            return None;
        }
        out.push_str(&text[last..edit.start]);
        out.push_str(&edit.new);
        last = edit.end;
    }
    out.push_str(&text[last..]);
    Some(out)
}
