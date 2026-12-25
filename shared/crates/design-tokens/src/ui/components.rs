use super::{shiori_layout, Metrics, Rect, UiTheme};
use crate::{Rgb, TokenSet};

/// The app logos, drawn from `art/logos`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Calculator,
    Clock,
    /// A stitched notebook.
    Notes,
    Calendar,
    /// Two sliders: Control Centre.
    Controls,
    /// A paper lantern.
    Helper,
    /// A folding fan, shaped like a signal.
    Network,
    /// A knotted cloth bundle.
    Archive,
    /// A lifebuoy.
    Recovery,
    Settings,
    /// A taped parcel.
    Packages,
    /// A globe with a bookmark.
    Browser,
    /// A sealed envelope.
    Mail,
    /// The sun behind a cloud.
    Weather,
    /// A hanging scroll with a mountain on it.
    Backgrounds,
    /// A pinwheel.
    Automation,
    /// An arrow up off its base.
    Updates,
    /// A page with a seal on it.
    Review,
    /// A folder.
    Explorer,
    Search,
    /// A chest of drawers.
    Storage,
    Notepad,
    /// A paint palette.
    Sketch,
    Clipboard,
    /// A camera.
    Screenshot,
    Media,
    /// Two pages, the front one with a picture.
    Preview,
    /// A torii gate.
    Launcher,
    /// A puzzle piece.
    Setup,
    /// A speech bubble with a voice in it.
    Jarvis,
    /// A screen with three panes.
    Workspaces,
    /// A hanging scroll.
    Widgets,
    /// Any file in a list.
    File,
    /// Any app that is not ours.
    App,
    /// Any open window.
    Window,
    /// A computer mouse, a page of Settings like the next five.
    Mouse,
    Keyboard,
    /// A round bell.
    Bell,
    /// A game controller.
    Games,
    /// An arcade machine.
    GameLibrary,
    /// A padlock.
    Privacy,
    /// An open eye.
    Ease,
    /// Our own plum blossom, for a part with no logo yet.
    LyfeOs,
}

impl IconKind {
    pub const ALL: [Self; 43] = [
        Self::Calculator,
        Self::Clock,
        Self::Notes,
        Self::Calendar,
        Self::Controls,
        Self::Helper,
        Self::Network,
        Self::Archive,
        Self::Recovery,
        Self::Settings,
        Self::Packages,
        Self::Browser,
        Self::Mail,
        Self::Weather,
        Self::Backgrounds,
        Self::Automation,
        Self::Updates,
        Self::Review,
        Self::Explorer,
        Self::Search,
        Self::Storage,
        Self::Notepad,
        Self::Sketch,
        Self::Clipboard,
        Self::Screenshot,
        Self::Media,
        Self::Preview,
        Self::Launcher,
        Self::Setup,
        Self::Jarvis,
        Self::Workspaces,
        Self::Widgets,
        Self::File,
        Self::App,
        Self::Window,
        Self::Mouse,
        Self::Keyboard,
        Self::Bell,
        Self::Games,
        Self::GameLibrary,
        Self::Privacy,
        Self::Ease,
        Self::LyfeOs,
    ];

    /// The logo of the app with this Setup id, or the plum blossom.
    pub fn for_app(id: &str) -> Self {
        match id {
            "calculator" => Self::Calculator,
            "clock" => Self::Clock,
            "notes" => Self::Notes,
            "calendar" => Self::Calendar,
            "control-centre" => Self::Controls,
            "helper" => Self::Helper,
            "network" => Self::Network,
            "archive" => Self::Archive,
            "recovery" => Self::Recovery,
            "settings" => Self::Settings,
            "packages" => Self::Packages,
            "browser-setup" => Self::Browser,
            "mail" => Self::Mail,
            "weather" => Self::Weather,
            "backgrounds" => Self::Backgrounds,
            "automation" => Self::Automation,
            "updates" => Self::Updates,
            "review" => Self::Review,
            "explorer" => Self::Explorer,
            "search" => Self::Search,
            "storage" => Self::Storage,
            "notepad" => Self::Notepad,
            "sketch" => Self::Sketch,
            "clipboard" => Self::Clipboard,
            "screenshot" => Self::Screenshot,
            "media" => Self::Media,
            "preview" => Self::Preview,
            "launcher" => Self::Launcher,
            "setup" => Self::Setup,
            "jarvis" | "jarvis-host" => Self::Jarvis,
            "workspaces" => Self::Workspaces,
            "widgets" => Self::Widgets,
            "game-library" => Self::GameLibrary,
            _ => Self::LyfeOs,
        }
    }

    pub(super) fn svg(self) -> &'static str {
        match self {
            Self::Calculator => include_str!("../../art/logos/calculator.svg"),
            Self::Clock => include_str!("../../art/logos/clock.svg"),
            Self::Notes => include_str!("../../art/logos/notes.svg"),
            Self::Calendar => include_str!("../../art/logos/calendar.svg"),
            Self::Controls => include_str!("../../art/logos/control-centre.svg"),
            Self::Helper => include_str!("../../art/logos/helper.svg"),
            Self::Network => include_str!("../../art/logos/network.svg"),
            Self::Archive => include_str!("../../art/logos/archive.svg"),
            Self::Recovery => include_str!("../../art/logos/recovery.svg"),
            Self::Settings => include_str!("../../art/logos/settings.svg"),
            Self::Packages => include_str!("../../art/logos/packages.svg"),
            Self::Browser => include_str!("../../art/logos/browser-setup.svg"),
            Self::Mail => include_str!("../../art/logos/mail.svg"),
            Self::Weather => include_str!("../../art/logos/weather.svg"),
            Self::Backgrounds => include_str!("../../art/logos/backgrounds.svg"),
            Self::Automation => include_str!("../../art/logos/automation.svg"),
            Self::Updates => include_str!("../../art/logos/updates.svg"),
            Self::Review => include_str!("../../art/logos/review.svg"),
            Self::Explorer => include_str!("../../art/logos/explorer.svg"),
            Self::Search => include_str!("../../art/logos/search.svg"),
            Self::Storage => include_str!("../../art/logos/storage.svg"),
            Self::Notepad => include_str!("../../art/logos/notepad.svg"),
            Self::Sketch => include_str!("../../art/logos/sketch.svg"),
            Self::Clipboard => include_str!("../../art/logos/clipboard.svg"),
            Self::Screenshot => include_str!("../../art/logos/screenshot.svg"),
            Self::Media => include_str!("../../art/logos/media.svg"),
            Self::Preview => include_str!("../../art/logos/preview.svg"),
            Self::Launcher => include_str!("../../art/logos/launcher.svg"),
            Self::Setup => include_str!("../../art/logos/setup.svg"),
            Self::Jarvis => include_str!("../../art/logos/jarvis.svg"),
            Self::Workspaces => include_str!("../../art/logos/workspaces.svg"),
            Self::Widgets => include_str!("../../art/logos/widgets.svg"),
            Self::File => include_str!("../../art/logos/file.svg"),
            Self::App => include_str!("../../art/logos/apps.svg"),
            Self::Window => include_str!("../../art/logos/window.svg"),
            Self::Mouse => include_str!("../../art/logos/mouse.svg"),
            Self::Keyboard => include_str!("../../art/logos/keyboard.svg"),
            Self::Bell => include_str!("../../art/logos/bell.svg"),
            Self::Games => include_str!("../../art/logos/games.svg"),
            Self::GameLibrary => include_str!("../../art/logos/game-library.svg"),
            Self::Privacy => include_str!("../../art/logos/privacy.svg"),
            Self::Ease => include_str!("../../art/logos/ease.svg"),
            Self::LyfeOs => include_str!("../../art/logos/lyfeos.svg"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipTone {
    Sakura,
    Sky,
    Mint,
}

impl ChipTone {
    fn palette_name(self) -> &'static str {
        match self {
            Self::Sakura => "sakura",
            Self::Sky => "sky",
            Self::Mint => "mint",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextColors {
    pub foreground: Rgb,
    pub background: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChipColors {
    pub text: Rgb,
    pub fill: Option<Rgb>,
    pub border: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardLayout {
    pub title: Rect,
    pub value: Rect,
    pub caption: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmptyStateLayout {
    pub icon: Rect,
    pub title: Rect,
    pub hint: Rect,
    pub button: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeterLayout {
    pub segments: Vec<Rect>,
    pub filled: usize,
    pub label: Rect,
    pub warning: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteRowLayout {
    pub text: Rect,
    pub keycaps: Vec<Rect>,
    pub shiori: Option<Rect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableRowLayout {
    pub row: Rect,
    pub divider: Rect,
    pub label: Rect,
    pub value: Rect,
    pub shiori: Option<Rect>,
}

fn width(rect: Rect) -> i32 {
    (rect.right - rect.left).max(0)
}

fn height(rect: Rect) -> i32 {
    (rect.bottom - rect.top).max(0)
}

fn inset(rect: Rect, padding: i32) -> Rect {
    let horizontal = padding.max(0).min(width(rect) / 2);
    let vertical = padding.max(0).min(height(rect) / 2);
    Rect {
        left: rect.left + horizontal,
        top: rect.top + vertical,
        right: rect.right - horizontal,
        bottom: rect.bottom - vertical,
    }
}

fn band(rect: &Rect, top: i32, band_height: i32) -> Rect {
    let top = top.clamp(rect.top, rect.bottom);
    Rect {
        left: rect.left,
        top,
        right: rect.right,
        bottom: (top + band_height.max(0)).min(rect.bottom),
    }
}

fn centered(rect: Rect, item_width: i32, item_height: i32) -> Rect {
    let item_width = item_width.max(0).min(width(rect));
    let item_height = item_height.max(0).min(height(rect));
    let left = rect.left + (width(rect) - item_width) / 2;
    let top = rect.top + (height(rect) - item_height) / 2;
    Rect {
        left,
        top,
        right: left + item_width,
        bottom: top + item_height,
    }
}

fn palette_color(name: &str, fallback: Rgb) -> Rgb {
    TokenSet::embedded().palette_color(name).unwrap_or(fallback)
}

pub fn scale_rect(rect: Rect, dpi: u32) -> Rect {
    Rect {
        left: Metrics::scale(rect.left, dpi),
        top: Metrics::scale(rect.top, dpi),
        right: Metrics::scale(rect.right, dpi),
        bottom: Metrics::scale(rect.bottom, dpi),
    }
}

pub fn kbd_colors(theme: UiTheme) -> TextColors {
    TextColors {
        foreground: theme.text,
        background: theme.surface_raised,
    }
}

pub fn chip_colors(theme: UiTheme, on: bool, tone: ChipTone) -> ChipColors {
    if on {
        let fill = palette_color(tone.palette_name(), theme.accent);
        ChipColors {
            text: palette_color("ink", theme.text),
            fill: Some(fill),
            border: fill,
        }
    } else {
        ChipColors {
            text: theme.text,
            fill: None,
            border: theme.border,
        }
    }
}

pub fn meter_fill_color(theme: UiTheme, warning: bool) -> Rgb {
    if warning {
        palette_color("rose", theme.danger)
    } else {
        theme.accent_fill
    }
}

pub fn card_layout(rect: Rect, dpi: u32) -> CardLayout {
    let metrics = Metrics::standard();
    let scale = |value| Metrics::scale(value, dpi);
    let inner = inset(rect, scale(metrics.window_padding));
    let title = band(&inner, inner.top, scale(metrics.font_small + 4));
    let value_top = (title.bottom + scale(metrics.gap / 2)).min(inner.bottom);
    let value = band(&inner, value_top, scale(metrics.font_title + 8));
    let caption_top = (value.bottom + scale(metrics.gap / 2)).min(inner.bottom);
    let caption = band(&inner, caption_top, scale(metrics.font_small + 4));
    CardLayout {
        title,
        value,
        caption,
    }
}

pub fn empty_state_layout(rect: Rect, dpi: u32) -> EmptyStateLayout {
    let metrics = Metrics::standard();
    let scale = |value| Metrics::scale(value, dpi);
    let inner = inset(rect, scale(metrics.window_padding));
    let icon_size = scale(32).min(width(inner)).min(height(inner));
    let title_height = scale(metrics.font_body + 6);
    let hint_height = scale(metrics.font_small + 4);
    let button_height = scale(metrics.control_height);
    let total_height = icon_size
        + scale(metrics.gap)
        + title_height
        + scale(metrics.gap / 2)
        + hint_height
        + scale(metrics.gap)
        + button_height;
    let mut y = inner.top + (height(inner) - total_height).max(0) / 2;
    let icon = centered(band(&inner, y, icon_size), icon_size, icon_size);
    y = (icon.bottom + scale(metrics.gap)).min(inner.bottom);
    let title = band(&inner, y, title_height);
    y = (title.bottom + scale(metrics.gap / 2)).min(inner.bottom);
    let hint = band(&inner, y, hint_height);
    y = (hint.bottom + scale(metrics.gap)).min(inner.bottom);
    let button = centered(
        band(&inner, y, button_height),
        scale(160).min(width(inner)),
        button_height,
    );
    EmptyStateLayout {
        icon,
        title,
        hint,
        button,
    }
}

pub fn meter_label(value: f64, max: f64) -> String {
    format!("{value:.1} / {max:.1} GiB")
}

pub fn meter_layout(rect: Rect, value: f64, max: f64, segments: usize) -> MeterLayout {
    meter_layout_dpi(rect, value, max, segments, 96)
}

pub fn meter_layout_dpi(
    rect: Rect,
    value: f64,
    max: f64,
    segments: usize,
    dpi: u32,
) -> MeterLayout {
    let metrics = Metrics::standard();
    let scale = |value| Metrics::scale(value, dpi);
    let label_height = scale(metrics.font_small + 4);
    let label = Rect {
        left: rect.left,
        top: (rect.bottom - label_height).max(rect.top),
        right: rect.right,
        bottom: rect.bottom,
    };
    let bar_bottom = (label.top - scale(metrics.gap)).max(rect.top);
    let bar = Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: bar_bottom,
    };
    let ratio = if value.is_finite() && max.is_finite() && max > 0.0 {
        (value / max).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let warning = value.is_finite() && max.is_finite() && max > 0.0 && value / max >= 0.9;
    let filled = ((ratio * segments as f64).floor() as usize).min(segments);
    if segments == 0 {
        return MeterLayout {
            segments: Vec::new(),
            filled: 0,
            label,
            warning,
        };
    }
    let count = segments as i32;
    let desired_gap = scale(metrics.gap);
    let gap = if segments > 1 && desired_gap * (count - 1) < width(bar) {
        desired_gap
    } else {
        0
    };
    let available = (width(bar) - gap * (count - 1)).max(0);
    let base_width = available / count;
    let remainder = available % count;
    let mut x = bar.left;
    let mut rectangles = Vec::with_capacity(segments);
    for index in 0..segments {
        let segment_width = base_width + i32::from((index as i32) < remainder);
        let right = x + segment_width;
        rectangles.push(Rect {
            left: x,
            top: bar.top,
            right,
            bottom: bar.bottom,
        });
        x = right + gap;
    }
    MeterLayout {
        segments: rectangles,
        filled,
        label,
        warning,
    }
}

pub fn kbd_width(label: &str, dpi: u32) -> i32 {
    let characters = label.encode_utf16().count() as i32;
    Metrics::scale(characters.saturating_mul(8).saturating_add(12), dpi)
}

pub fn palette_row_layout(row: Rect, text_w: i32, keys: &[&str]) -> PaletteRowLayout {
    palette_row_layout_dpi(row, text_w, keys, 96)
}

pub fn palette_row_layout_dpi(row: Rect, text_w: i32, keys: &[&str], dpi: u32) -> PaletteRowLayout {
    let metrics = Metrics::standard();
    let scale = |value| Metrics::scale(value, dpi);
    let padding = scale(metrics.gap);
    let key_gap = scale(metrics.gap);
    let key_height = scale(metrics.font_small + 8);
    let key_top = row.top + (height(row) - key_height).max(0) / 2;
    let mut right = (row.right - padding).max(row.left);
    let mut keycaps = Vec::with_capacity(keys.len());
    for label in keys.iter().rev() {
        let key_right = right.max(row.left);
        let key_left = (key_right - kbd_width(label, dpi)).max(row.left);
        keycaps.push(Rect {
            left: key_left,
            top: key_top.min(row.bottom),
            right: key_right,
            bottom: (key_top + key_height)
                .min(row.bottom)
                .max(key_top.min(row.bottom)),
        });
        right = key_left - key_gap;
    }
    keycaps.reverse();
    let content_right = keycaps
        .first()
        .map(|key| (key.left - key_gap).max(row.left))
        .unwrap_or((row.right - padding).max(row.left));
    let content = Rect {
        left: row.left,
        top: row.top,
        right: content_right,
        bottom: row.bottom,
    };
    let selection = shiori_layout(content, text_w.max(0), scale(metrics.font_body + 6), dpi);
    PaletteRowLayout {
        text: selection.text,
        keycaps,
        shiori: selection.ribbon,
    }
}

pub fn tab_layout(rect: Rect, labels: &[&str], widths: &[i32]) -> Vec<Rect> {
    tab_layout_dpi(rect, labels, widths, 96)
}

pub fn tab_layout_dpi(rect: Rect, labels: &[&str], widths: &[i32], dpi: u32) -> Vec<Rect> {
    assert_eq!(labels.len(), widths.len(), "each tab needs a width");
    let mut left = rect.left;
    labels
        .iter()
        .zip(widths)
        .map(|(_, width)| {
            let right = (left + Metrics::scale((*width).max(0), dpi)).min(rect.right);
            let tab = Rect {
                left,
                top: rect.top,
                right,
                bottom: rect.bottom,
            };
            left = right;
            tab
        })
        .collect()
}

pub fn table_row_layout(
    rect: Rect,
    index: usize,
    label_width: i32,
    value_width: i32,
) -> TableRowLayout {
    table_row_layout_dpi(rect, index, label_width, value_width, 96)
}

pub fn table_row_layout_dpi(
    rect: Rect,
    index: usize,
    label_width: i32,
    value_width: i32,
    dpi: u32,
) -> TableRowLayout {
    let metrics = Metrics::standard();
    let scale = |value| Metrics::scale(value, dpi);
    let row_height = scale(metrics.control_height);
    let top = rect
        .top
        .saturating_add(row_height.saturating_mul(index as i32))
        .min(rect.bottom);
    let row = Rect {
        left: rect.left,
        top,
        right: rect.right,
        bottom: (top + row_height).min(rect.bottom),
    };
    let divider_height = scale(1).max(1).min(height(row));
    let divider = Rect {
        left: row.left,
        top: row.bottom - divider_height,
        right: row.right,
        bottom: row.bottom,
    };
    let padded = inset(
        Rect {
            left: row.left,
            top: row.top,
            right: row.right,
            bottom: divider.top,
        },
        scale(metrics.gap),
    );
    let content = Rect {
        left: padded.left,
        top: row.top,
        right: padded.right,
        bottom: divider.top,
    };
    let value_width = scale(value_width.max(0)).min(width(content));
    let value = centered(
        Rect {
            left: (content.right - value_width).max(content.left),
            top: content.top,
            right: content.right,
            bottom: content.bottom,
        },
        value_width,
        scale(metrics.font_body + 6),
    );
    let label_right = if value_width > 0 {
        (value.left - scale(metrics.gap)).max(content.left)
    } else {
        content.right
    };
    let selection = shiori_layout(row, label_width.max(0), scale(metrics.font_body + 6), dpi);
    let label_left = selection
        .ribbon
        .map(|ribbon| (ribbon.right + scale(metrics.gap)).min(label_right))
        .unwrap_or(content.left);
    let label = centered(
        Rect {
            left: label_left,
            top: content.top,
            right: label_right,
            bottom: content.bottom,
        },
        width(Rect {
            left: label_left,
            top: content.top,
            right: label_right,
            bottom: content.bottom,
        }),
        scale(metrics.font_body + 6),
    );
    TableRowLayout {
        row,
        divider,
        label,
        value,
        shiori: selection.ribbon,
    }
}

pub fn placeholder_layout(rect: Rect, lines: usize) -> Vec<Rect> {
    placeholder_layout_dpi(rect, lines, 96)
}

pub fn placeholder_layout_dpi(rect: Rect, lines: usize, dpi: u32) -> Vec<Rect> {
    let metrics = Metrics::standard();
    let bar_height = Metrics::scale(8, dpi);
    let gap = Metrics::scale(metrics.gap, dpi);
    let mut bars = Vec::with_capacity(lines);
    for index in 0..lines {
        let top = rect
            .top
            .saturating_add((bar_height + gap).saturating_mul(index as i32));
        if top >= rect.bottom {
            break;
        }
        bars.push(Rect {
            left: rect.left,
            top,
            right: rect.right,
            bottom: (top + bar_height).min(rect.bottom),
        });
    }
    bars
}
