//! Syntax highlighting for the editor and the Markdown preview, built on
//! the shared `syntax-highlight` crate with colours from the shared
//! `design-tokens` crate.
//!
//! Plain text is the default and the fastest path: [`Highlighter::Plain`]
//! returns a single span without running any lexer. A language is chosen by
//! file extension; unknown extensions stay plain.

use crate::theme::Theme;
use design_tokens::Rgb;
use std::path::Path;
pub use syntax_highlight::Scope;
use syntax_highlight::{highlight, Language, Span};

/// How a buffer's text is highlighted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Highlighter {
    /// No lexing: one span for the whole text. Default and fastest path.
    Plain,
    Syntax(Language),
}

impl Highlighter {
    /// Choose a highlighter from a file path's extension. Plain text when
    /// the extension is missing or unknown.
    pub fn for_path(path: &Path) -> Self {
        match Language::from_path(path) {
            Some(lang) => Self::Syntax(lang),
            None => Self::Plain,
        }
    }

    pub fn for_name(name: &str) -> Self {
        match Language::from_name(name) {
            Some(lang) => Self::Syntax(lang),
            None => Self::Plain,
        }
    }

    pub fn language(&self) -> Option<Language> {
        match self {
            Self::Plain => None,
            Self::Syntax(lang) => Some(*lang),
        }
    }

    /// Highlight `text`. Plain text yields exactly one span covering it.
    pub fn highlight(&self, text: &str) -> Vec<Span> {
        match self {
            Self::Plain => {
                if text.is_empty() {
                    Vec::new()
                } else {
                    vec![Span {
                        start: 0,
                        end: text.len(),
                        scope: Scope::Text,
                    }]
                }
            }
            Self::Syntax(lang) => highlight(*lang, text),
        }
    }
}

/// A span with its resolved colour, ready for a front-end to paint.
#[derive(Debug, Clone, PartialEq)]
pub struct ColoredSpan {
    pub start: usize,
    pub end: usize,
    pub scope: Scope,
    pub color: Rgb,
}

/// Resolve highlighter spans to colours for a theme.
pub fn colorize(spans: &[Span], theme: &Theme) -> Vec<ColoredSpan> {
    spans
        .iter()
        .map(|s| ColoredSpan {
            start: s.start,
            end: s.end,
            scope: s.scope,
            color: theme.syntax(s.scope),
        })
        .collect()
}

/// Highlight and colorize in one call.
pub fn highlight_colored(highlighter: &Highlighter, text: &str, theme: &Theme) -> Vec<ColoredSpan> {
    colorize(&highlighter.highlight(text), theme)
}
