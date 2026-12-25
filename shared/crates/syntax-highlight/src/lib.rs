//! Small, dependency-free syntax highlighter for LyfeOS code and log views.
//!
//! [`highlight`] splits source text into [`Span`]s tagged with a [`Scope`].
//! Scopes map one-to-one onto the `themes.<name>.syntax` colours in the
//! shared design tokens, so every LyfeOS view colours code the same way.
//! The lexers are deliberately simple (no grammars, no regex): they are
//! linear-time, never panic on malformed input, and cover the whole input.

mod lexers;
mod render;

pub use render::{to_ansi, to_html, RenderError};

/// What a piece of code is, for colouring. Names match the design-token
/// keys under `themes.<name>.syntax`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Scope {
    Text,
    Comment,
    Keyword,
    Function,
    Variable,
    Type,
    String,
    Number,
    Constant,
    Operator,
    Macro,
    Property,
    Heading,
    Link,
}

impl Scope {
    /// The design-token key for this scope.
    pub fn token(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Comment => "comment",
            Self::Keyword => "keyword",
            Self::Function => "function",
            Self::Variable => "variable",
            Self::Type => "type",
            Self::String => "string",
            Self::Number => "number",
            Self::Constant => "constant",
            Self::Operator => "operator",
            Self::Macro => "macro",
            Self::Property => "property",
            Self::Heading => "heading",
            Self::Link => "link",
        }
    }
}

/// A byte range of the source and its scope. Ranges are contiguous, cover the
/// whole input, and always fall on UTF-8 character boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub scope: Scope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Language {
    Rust,
    Json,
    Toml,
    Shell,
    PowerShell,
    Markdown,
}

impl Language {
    /// Picks a language from a file extension (without the dot), case-insensitively.
    pub fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "rs" => Self::Rust,
            "json" | "jsonc" | "jsonl" => Self::Json,
            "toml" | "lock" => Self::Toml,
            "sh" | "bash" | "zsh" => Self::Shell,
            "ps1" | "psm1" | "psd1" => Self::PowerShell,
            "md" | "markdown" => Self::Markdown,
            _ => return None,
        })
    }

    /// Picks a language from a Markdown fence tag such as `rust` or `bash`.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "rust" => Self::Rust,
            "shell" | "console" | "shellsession" => Self::Shell,
            "powershell" | "pwsh" | "ps" => Self::PowerShell,
            other => return Self::from_extension(other),
        })
    }

    /// Picks a language from a file path's extension.
    pub fn from_path(path: &std::path::Path) -> Option<Self> {
        Self::from_extension(path.extension()?.to_str()?)
    }
}

/// Splits `src` into scoped spans. Adjacent spans never share a scope.
pub fn highlight(language: Language, src: &str) -> Vec<Span> {
    let mut out = lexers::Out::default();
    lexers::run(language, src, 0, &mut out);
    out.finish(src.len())
}
