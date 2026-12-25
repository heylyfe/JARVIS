use crate::{Scope, Span};
use design_tokens::{Rgb, TokenError, TokenSet};
use std::fmt::Write;

pub type RenderError = TokenError;

fn colour(theme: &str, scope: Scope) -> Result<Rgb, TokenError> {
    TokenSet::embedded().syntax_color(theme, scope.token())
}

/// Replaces control characters that a terminal could interpret (ESC, C1, …)
/// so printing a file can never inject escape sequences.
fn push_safe(out: &mut String, text: &str) {
    for ch in text.chars() {
        let control = ch.is_control() && !matches!(ch, '\n' | '\t' | '\r');
        out.push(if control { '\u{FFFD}' } else { ch });
    }
}

/// 24-bit ANSI colour output for terminals. `theme` is a design-token theme
/// name (`dark`, `light` or `high-contrast`). Plain text keeps the terminal's
/// own foreground colour.
pub fn to_ansi(src: &str, spans: &[Span], theme: &str) -> Result<String, RenderError> {
    let mut out = String::with_capacity(src.len() * 2);
    for span in spans {
        let text = &src[span.start..span.end];
        if span.scope == Scope::Text {
            push_safe(&mut out, text);
            continue;
        }
        let c = colour(theme, span.scope)?;
        // Colour each line separately so pagers and line-based views never
        // see a colour carried across a newline.
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            if !line.is_empty() {
                let _ = write!(out, "\x1b[38;2;{};{};{}m", c.r, c.g, c.b);
                push_safe(&mut out, line);
                out.push_str("\x1b[0m");
            }
        }
    }
    Ok(out)
}

fn push_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

/// Escaped HTML with inline colours, for web-based previews and docs.
pub fn to_html(src: &str, spans: &[Span], theme: &str) -> Result<String, RenderError> {
    let mut out = String::with_capacity(src.len() * 2);
    for span in spans {
        let text = &src[span.start..span.end];
        if span.scope == Scope::Text {
            push_escaped(&mut out, text);
        } else {
            let c = colour(theme, span.scope)?;
            let _ = write!(
                out,
                "<span class=\"tok-{}\" style=\"color:{}\">",
                span.scope.token(),
                c.to_hex()
            );
            push_escaped(&mut out, text);
            out.push_str("</span>");
        }
    }
    Ok(out)
}
