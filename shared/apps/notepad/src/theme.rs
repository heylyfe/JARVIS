//! Theme access for the view model: solid-surface LyfeOS colours from the
//! shared `design-tokens` crate, including the syntax colours shared with
//! the `syntax-highlight` crate. Dark and light (and high-contrast) are
//! supported; there is no glass, blur or animation anywhere.

use design_tokens::{Rgb, TokenSet};
use syntax_highlight::Scope;

/// A resolved theme over the embedded canonical tokens.
pub struct Theme {
    name: &'static str,
    tokens: &'static TokenSet,
}

/// All theme names defined by the tokens.
pub const THEME_NAMES: [&str; 3] = ["dark", "light", "high-contrast"];

impl Theme {
    pub fn by_name(name: &str) -> Self {
        let name: &'static str = match name {
            "light" => "light",
            "high-contrast" => "high-contrast",
            _ => "dark",
        };
        Self {
            name,
            tokens: TokenSet::embedded(),
        }
    }

    pub fn dark() -> Self {
        Self::by_name("dark")
    }

    pub fn light() -> Self {
        Self::by_name("light")
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// A UI colour role (`background`, `surface`, `text`, `textMuted`,
    /// `accent`, `focusRing`, `border`, ...). Unknown roles fall back to
    /// the text colour so a missing token can never panic the UI.
    pub fn color(&self, role: &str) -> Rgb {
        self.tokens
            .theme_color(self.name, role)
            .or_else(|_| self.tokens.theme_color(self.name, "text"))
            .unwrap_or(Rgb {
                r: 0x17,
                g: 0x17,
                b: 0x1B,
            })
    }

    /// The syntax colour for a highlighter scope, from
    /// `themes.<name>.syntax` in the shared tokens.
    pub fn syntax(&self, scope: Scope) -> Rgb {
        self.tokens
            .syntax_color(self.name, scope.token())
            .unwrap_or_else(|_| self.color("text"))
    }

    pub fn background(&self) -> Rgb {
        self.color("background")
    }

    pub fn foreground(&self) -> Rgb {
        self.color("text")
    }

    pub fn accent(&self) -> Rgb {
        self.color("accent")
    }

    pub fn muted(&self) -> Rgb {
        self.color("textMuted")
    }
}
