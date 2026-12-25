//! Find and replace over text, literal or regex, with char-offset results.
//!
//! Literal queries are escaped and run through the `regex` crate too, so
//! case-insensitive matching is Unicode-aware and identical in both modes.
//! Matches are reported as char offsets; the byte-to-char conversion walks
//! the text once per call regardless of match count.

use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use std::fmt;

/// How a query is interpreted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub regex: bool,
    pub whole_word: bool,
}

/// A match as char offsets into the searched text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug)]
pub enum FindError {
    EmptyQuery,
    Regex(regex::Error),
}

impl fmt::Display for FindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyQuery => write!(f, "empty query"),
            Self::Regex(e) => write!(f, "invalid regex: {e}"),
        }
    }
}

impl std::error::Error for FindError {}

fn build_regex(query: &str, opts: &FindOptions) -> Result<regex::Regex, FindError> {
    if query.is_empty() {
        return Err(FindError::EmptyQuery);
    }
    let pattern = if opts.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let pattern = if opts.whole_word {
        format!("\\b(?:{pattern})\\b")
    } else {
        pattern
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case_sensitive)
        .build()
        .map_err(FindError::Regex)
}

/// Convert sorted byte offsets to char offsets in one walk over `text`.
fn bytes_to_chars(text: &str, byte_offsets: &[usize]) -> Vec<usize> {
    let mut out = Vec::with_capacity(byte_offsets.len());
    let mut iter = byte_offsets.iter().peekable();
    for (char_idx, (byte_idx, _)) in text.char_indices().enumerate() {
        while iter.peek().is_some_and(|&&b| b == byte_idx) {
            out.push(char_idx);
            iter.next();
        }
    }
    let char_len = text.chars().count();
    while iter.peek().is_some_and(|&&b| b == text.len()) {
        out.push(char_len);
        iter.next();
    }
    out
}

/// All matches in `text`, in ascending order.
pub fn find_all(text: &str, query: &str, opts: &FindOptions) -> Result<Vec<Match>, FindError> {
    let re = build_regex(query, opts)?;
    let mut byte_ranges: Vec<(usize, usize)> =
        re.find_iter(text).map(|m| (m.start(), m.end())).collect();
    // Guard against zero-width matches looping replace-all forever.
    byte_ranges.retain(|(s, e)| s < e);
    let mut offsets: Vec<usize> = Vec::with_capacity(byte_ranges.len() * 2);
    for (s, e) in &byte_ranges {
        offsets.push(*s);
        offsets.push(*e);
    }
    let chars = bytes_to_chars(text, &offsets);
    Ok(byte_ranges
        .iter()
        .enumerate()
        .map(|(i, _)| Match {
            start: chars[i * 2],
            end: chars[i * 2 + 1],
        })
        .collect())
}

/// First match at or after char offset `from`. With `wrap`, continues from
/// the start when nothing matches after `from`.
pub fn find_next(
    text: &str,
    query: &str,
    from: usize,
    opts: &FindOptions,
    wrap: bool,
) -> Result<Option<Match>, FindError> {
    let byte_from = char_to_byte(text, from);
    let re = build_regex(query, opts)?;
    let found = re
        .find_at(text, byte_from)
        .filter(|m| m.start() < m.end())
        .or_else(|| {
            if wrap {
                re.find(text).filter(|m| m.start() < m.end())
            } else {
                None
            }
        });
    match found {
        Some(m) => {
            let chars = bytes_to_chars(text, &[m.start(), m.end()]);
            Ok(Some(Match {
                start: chars[0],
                end: chars[1],
            }))
        }
        None => Ok(None),
    }
}

/// Byte offset of char position `char_idx` (clamped to the text length).
pub fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(text.len())
}

/// Replace all matches in one pass. Returns the new text and the exact
/// replacement count. `$` expansion follows the `regex` crate rules when
/// `opts.regex` is set; literal mode inserts the replacement as plain text.
/// Zero-width matches are skipped (they cannot be replaced safely).
pub fn replace_all(
    text: &str,
    query: &str,
    replacement: &str,
    opts: &FindOptions,
) -> Result<(String, usize), FindError> {
    let re = build_regex(query, opts)?;
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    let mut count = 0usize;
    for caps in re.captures_iter(text) {
        let m = caps.get(0).expect("group 0 always exists");
        if m.start() == m.end() {
            continue;
        }
        out.push_str(&text[last..m.start()]);
        if opts.regex {
            caps.expand(replacement, &mut out);
        } else {
            out.push_str(replacement);
        }
        last = m.end();
        count += 1;
    }
    if count == 0 {
        return Ok((text.to_string(), 0));
    }
    out.push_str(&text[last..]);
    Ok((out, count))
}
