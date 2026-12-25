//! Framework-neutral design tokens for LyfeOS.
//!
//! The canonical source is [`EMBEDDED_JSON`], a plain JSON file that any
//! framework or tool can read directly. This crate parses it, resolves
//! `{pointer.to.token}` aliases, and exposes WCAG contrast math so tests and
//! consumers can enforce accessibility invariants.

mod color;
pub mod pets;
mod tokens;
pub mod ui;

pub use color::{ParseColorError, Rgb};
pub use tokens::{ContrastPair, TokenError, TokenSet};

/// Canonical design tokens, shared by every framework consumer.
pub const EMBEDDED_JSON: &str = include_str!("../design-tokens.json");

/// Code-highlighting scopes every theme defines under `themes.<name>.syntax`.
pub const SYNTAX_SCOPES: [&str; 17] = [
    "text", "comment", "keyword", "function", "variable", "type", "string", "number", "constant",
    "operator", "macro", "property", "heading", "link", "error", "warning", "success",
];

/// Terminal scheme slots defined under `terminal.dark` and `terminal.light`.
pub const TERMINAL_SLOTS: [&str; 20] = [
    "background",
    "foreground",
    "cursor",
    "selectionBackground",
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "purple",
    "cyan",
    "white",
    "brightBlack",
    "brightRed",
    "brightGreen",
    "brightYellow",
    "brightBlue",
    "brightPurple",
    "brightCyan",
    "brightWhite",
];
