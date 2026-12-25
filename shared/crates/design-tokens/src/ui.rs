//! Ready-to-use UI values for native LyfeOS apps.
//!
//! Every app used to resolve the same roles, fonts and pixel sizes by hand,
//! and they drifted (different fonts, button fills with too little contrast,
//! light-only windows). This module is the one place that turns the JSON
//! tokens into plain values: a [`UiTheme`] of colours, [`Metrics`] in
//! 96-DPI pixels, and the [`fonts`] faces. Missing optional roles fall back
//! so a UI can never panic on a token.

use crate::color::Rgb;
use crate::tokens::TokenSet;

pub mod art;
pub mod bloom;
mod components;
pub mod logo;
pub mod motion;
pub mod startup;

pub use components::*;

#[cfg(windows)]
#[path = "ui/win32.rs"]
pub mod win32;

/// Windows edit boxes only break lines at CR LF; a lone LF runs the lines together.
#[cfg(any(windows, test))]
fn control_lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

#[cfg(test)]
#[test]
fn control_lines_never_doubles_a_break() {
    assert_eq!(control_lines("a\nb\r\nc\n"), "a\r\nb\r\nc\r\n");
}

/// Theme names in the order apps should offer them.
pub const THEME_NAMES: [&str; 3] = ["light", "dark", "high-contrast"];

/// Font faces for native UI. Windows ships both; GDI falls back on its own
/// when a face is missing, so no font files are bundled.
pub mod fonts {
    /// Gothic sans for all functional UI (labels, buttons, lists).
    pub const UI: &str = "Yu Gothic UI";
    /// Mincho serif, only for artistic accents (titles, startup art).
    pub const SERIF: &str = "Yu Mincho";
    /// Monospace for code and logs in GDI apps. Consolas is on every
    /// Windows install; GDI takes one face with no fallback list, so the
    /// CSS stack's Cascadia Code is not used here.
    pub const MONO: &str = "Consolas";
}

/// Every colour a window needs, resolved for one theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiTheme {
    pub name: &'static str,
    pub background: Rgb,
    pub surface: Rgb,
    /// Inputs, menus and hovered rows. Falls back to `surface`.
    pub surface_raised: Rgb,
    pub text: Rgb,
    pub text_muted: Rgb,
    /// Link and selected-item text colour.
    pub accent: Rgb,
    /// Fill of primary buttons and selection pills. Falls back to `accent`.
    pub accent_fill: Rgb,
    /// Text on `accent_fill`.
    pub accent_text: Rgb,
    pub focus_ring: Rgb,
    pub border: Rgb,
    pub danger: Rgb,
}

/// The theme saved in the shared LyfeOS settings file, or `None` to follow
/// Windows (also when the file is missing or unreadable).
pub fn saved_theme(settings_json: &str) -> Option<&'static str> {
    let json: serde_json::Value = serde_json::from_str(settings_json).ok()?;
    let saved = json["values"]["appearance.theme"]["value"].as_str()?;
    THEME_NAMES.into_iter().find(|name| *name == saved)
}

impl UiTheme {
    /// Theme by name; unknown names get `dark`, the LyfeOS default.
    pub fn named(name: &str) -> Self {
        let name: &'static str = match name {
            "light" => "light",
            "high-contrast" => "high-contrast",
            _ => "dark",
        };
        let tokens = TokenSet::embedded();
        let fallback = Rgb {
            r: 0x17,
            g: 0x17,
            b: 0x1B,
        };
        let role = |role: &str| tokens.theme_color(name, role).ok();
        let required = |r: &str| role(r).unwrap_or(fallback);
        let surface = required("surface");
        let accent = required("accent");
        Self {
            name,
            background: required("background"),
            surface,
            surface_raised: role("surfaceRaised").unwrap_or(surface),
            text: required("text"),
            text_muted: required("textMuted"),
            accent,
            accent_fill: role("accentStrong").unwrap_or(accent),
            accent_text: required("accentText"),
            focus_ring: required("focusRing"),
            border: required("border"),
            danger: tokens
                .syntax_color(name, "error")
                .unwrap_or_else(|_| required("text")),
        }
    }

    pub fn light() -> Self {
        Self::named("light")
    }

    pub fn dark() -> Self {
        Self::named("dark")
    }

    pub fn high_contrast() -> Self {
        Self::named("high-contrast")
    }
}

/// Win32 `COLORREF` (0x00BBGGRR) for a colour.
pub const fn colorref(c: Rgb) -> u32 {
    (c.r as u32) | ((c.g as u32) << 8) | ((c.b as u32) << 16)
}

/// Layout sizes in 96-DPI pixels; scale with [`Metrics::scale`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    /// Space between a window edge and its content.
    pub window_padding: i32,
    /// Space between neighbouring controls.
    pub gap: i32,
    /// Height of buttons, inputs and single-line rows.
    pub control_height: i32,
    /// Focus ring stroke width (never thinner than 2 px).
    pub focus_width: i32,
    /// Radius of buttons, inputs and tiles.
    pub radius: i32,
    /// Radius of cards and panels.
    pub radius_large: i32,
    /// Body text size.
    pub font_body: i32,
    /// Secondary labels and status bars.
    pub font_small: i32,
    /// Window and section titles.
    pub font_title: i32,
    /// Icon size in lists and toolbars.
    pub icon: i32,
}

impl Metrics {
    /// The standard LyfeOS sizes, read from the tokens.
    pub fn standard() -> Self {
        let tokens = TokenSet::embedded();
        let px = |pointer: &str, fallback: i32| {
            let mut node = tokens.root();
            for part in pointer.split('.') {
                match node.get(part) {
                    Some(next) => node = next,
                    None => return fallback,
                }
            }
            node.as_str()
                .and_then(|s| s.strip_suffix("px"))
                .and_then(|s| s.parse().ok())
                .unwrap_or(fallback)
        };
        Self {
            window_padding: px("layout.windowPadding", 16),
            gap: px("layout.gap", 8),
            control_height: px("layout.controlHeight", 32),
            focus_width: px("layout.focusWidth", 2),
            radius: px("radii.lg", 12),
            radius_large: px("radii.xl", 20),
            font_body: px("typography.fontSize.sm", 14),
            font_small: px("typography.fontSize.xs", 12),
            font_title: px("typography.fontSize.lg", 20),
            icon: px("layout.icon", 20),
        }
    }

    /// Scales a 96-DPI size to `dpi`, rounding to the nearest pixel.
    pub fn scale(value: i32, dpi: u32) -> i32 {
        let dpi = dpi.max(96) as i64;
        ((value as i64 * dpi + 48) / 96) as i32
    }
}

/// A rectangle in device pixels (`right` and `bottom` exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn intersects(&self, other: &Rect) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

/// Where the shiori ribbon and a centred label go inside an active item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShioriLayout {
    /// `None` when the label needs the space: the ribbon is then left out
    /// (the item still shows accent text and an accent hairline).
    pub ribbon: Option<Rect>,
    /// The box the label is drawn in, never overlapping the ribbon.
    pub text: Rect,
}

/// Places the ribbon (4 × 12 px, 12 px from the left edge, hanging from the
/// top) and a label of `text_width` x `text_height` pixels centred in `item`.
/// The ribbon never covers the label: the label moves right to clear it,
/// and if it still does not fit the ribbon is dropped.
pub fn shiori_layout(item: Rect, text_width: i32, text_height: i32, dpi: u32) -> ShioriLayout {
    let s = |v: i32| Metrics::scale(v, dpi);
    let ribbon = Rect {
        left: item.left + s(12),
        top: item.top,
        right: item.left + s(16),
        bottom: item.top + s(12),
    };
    let width = item.right - item.left;
    let height = item.bottom - item.top;
    let top = item.top + (height - text_height).max(0) / 2;
    let centred = item.left + (width - text_width).max(0) / 2;
    let clear = ribbon.right + s(4);
    let text = |left: i32| Rect {
        left,
        top,
        right: (left + text_width).min(item.right),
        bottom: (top + text_height).min(item.bottom),
    };
    let candidate = text(centred.max(clear));
    // Fits if the shifted label still ends inside the item's side padding
    // and does not overlap the ribbon vertically or horizontally.
    if candidate.left + text_width <= item.right - s(4) && !candidate.intersects(&ribbon) {
        ShioriLayout {
            ribbon: Some(ribbon),
            text: candidate,
        }
    } else {
        ShioriLayout {
            ribbon: None,
            text: text(centred),
        }
    }
}
