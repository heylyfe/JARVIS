//! Quick-switcher fuzzy matching and full-text search result types.

use serde::{Deserialize, Serialize};

/// A quick-switcher (Ctrl+O) result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickPick {
    pub rel_path: String,
    pub title: String,
    pub score: i64,
    #[serde(default)]
    pub is_inbox: bool,
}

/// A full-text search hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub rel_path: String,
    pub title: String,
    pub score: usize,
    pub snippet: String,
}

/// Subsequence fuzzy match with bonuses for consecutive matches and matches
/// at the start or after a separator. Returns `None` when `query` is not a
/// subsequence of `candidate` (case-insensitive).
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let query: Vec<char> = query.to_lowercase().chars().collect();
    let candidate: Vec<char> = candidate.to_lowercase().chars().collect();
    let mut score = 0i64;
    let mut qi = 0usize;
    let mut prev_match: Option<usize> = None;
    for (ci, &c) in candidate.iter().enumerate() {
        if qi >= query.len() {
            break;
        }
        if c == query[qi] {
            score += 1;
            if let Some(prev) = prev_match {
                if prev + 1 == ci {
                    score += 8; // consecutive
                } else {
                    score -= (ci - prev) as i64; // gap penalty
                }
            }
            if ci == 0 || matches!(candidate[ci - 1], '/' | ' ' | '-' | '_') {
                score += 10; // boundary bonus
            }
            prev_match = Some(ci);
            qi += 1;
        }
    }
    if qi == query.len() {
        // Prefer shorter candidates (closer match).
        score -= candidate.len() as i64 / 4;
        Some(score)
    } else {
        None
    }
}

/// Rank notes for the quick switcher. Matches against title first, then
/// path; title matches rank higher.
pub fn rank_quick_picks(
    query: &str,
    notes: impl Iterator<Item = (String, String)>,
) -> Vec<QuickPick> {
    let mut picks = Vec::new();
    for (rel_path, title) in notes {
        let title_score = fuzzy_score(query, &title).map(|s| s + 100);
        let path_score = fuzzy_score(query, &rel_path);
        let score = match (title_score, path_score) {
            (Some(a), Some(b)) => a.max(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => continue,
        };
        picks.push(QuickPick {
            is_inbox: super::inbox::is_inbox_path(&rel_path),
            rel_path,
            title,
            score,
        });
    }
    picks.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });
    picks
}

/// Extract a snippet around the first occurrence of any term (byte
/// offsets), on char boundaries.
pub fn make_snippet(text: &str, positions: &[u32], radius: usize) -> String {
    let Some(&first) = positions.iter().min() else {
        return String::new();
    };
    let start = (first as usize).saturating_sub(radius);
    let end = (first as usize + radius).min(text.len());
    let start = floor_char_boundary(text, start);
    let end = ceil_char_boundary(text, end);
    let snippet = text[start..end].replace('\n', " ");
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(snippet.trim());
    if end < text.len() {
        out.push('…');
    }
    out
}

fn floor_char_boundary(text: &str, mut idx: usize) -> usize {
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(text: &str, mut idx: usize) -> usize {
    while idx < text.len() && !text.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}
