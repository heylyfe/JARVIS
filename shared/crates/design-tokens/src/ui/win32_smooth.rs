//! Smooth shapes for windows drawn with GDI, which has no smooth curves of its
//! own. Round boxes are blended at the corners; icons are drawn from the
//! distance to their lines, which stays sharp at any size.

use super::fill_rect;
use crate::ui::{colorref, Metrics, UiTheme};
use crate::Rgb;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi as gdi;

pub fn mix(from: Rgb, to: Rgb, amount: f32) -> Rgb {
    let part = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Rgb {
        r: part(from.r, to.r),
        g: part(from.g, to.g),
        b: part(from.b, to.b),
    }
}

pub fn inset(rect: RECT, by: i32) -> RECT {
    RECT {
        left: rect.left + by,
        top: rect.top + by,
        right: rect.right - by,
        bottom: rect.bottom - by,
    }
}

/// A square of `size` in the middle of `rect`.
pub fn centered(rect: RECT, size: i32) -> RECT {
    let left = (rect.left + rect.right - size) / 2;
    let top = (rect.top + rect.bottom - size) / 2;
    RECT {
        left,
        top,
        right: left + size,
        bottom: top + size,
    }
}

/// A box with smooth corners, on top of one solid colour (`behind`). What is
/// outside the corners stays as it is.
#[allow(clippy::too_many_arguments)]
pub fn round_box(
    hdc: gdi::HDC,
    rect: RECT,
    radius: i32,
    edge_width: i32,
    fill: Rgb,
    edge: Rgb,
    behind: Rgb,
) {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 {
        return;
    }
    let radius = radius.min(width / 2).min(height / 2);
    // Two crossed bars, which leave the corners alone.
    for (by, color) in [(0, edge), (edge_width, fill)] {
        let part = inset(rect, by);
        let (left, right) = (rect.left + radius, rect.right - radius);
        let (top, bottom) = (rect.top + radius, rect.bottom - radius);
        fill_rect(
            hdc,
            &RECT {
                left,
                right,
                ..part
            },
            color,
        );
        fill_rect(
            hdc,
            &RECT {
                top,
                bottom,
                ..part
            },
            color,
        );
    }
    let r = radius as f32;
    for y in 0..radius {
        for x in 0..radius {
            let distance = (r - x as f32 - 0.5).hypot(r - y as f32 - 0.5);
            let outer = (r - distance + 0.5).clamp(0.0, 1.0);
            if outer == 0.0 {
                continue;
            }
            let inner = (r - edge_width as f32 - distance + 0.5).clamp(0.0, 1.0);
            let color = colorref(mix(mix(behind, edge, outer), fill, inner));
            for px in [rect.left + x, rect.right - 1 - x] {
                for py in [rect.top + y, rect.bottom - 1 - y] {
                    unsafe {
                        gdi::SetPixelV(hdc, px, py, color);
                    }
                }
            }
        }
    }
}

/// A card on the window's background.
pub fn card(hdc: gdi::HDC, rect: RECT, theme: &UiTheme, dpi: u32) {
    round_box(
        hdc,
        rect,
        Metrics::scale(Metrics::standard().radius_large, dpi),
        Metrics::scale(1, dpi),
        theme.surface,
        theme.border,
        theme.background,
    );
}

/// The box around something to type in. `radius` is in device pixels.
pub fn field(
    hdc: gdi::HDC,
    rect: RECT,
    radius: i32,
    focused: bool,
    behind: Rgb,
    theme: &UiTheme,
    dpi: u32,
) {
    let (edge, width) = if focused {
        (theme.focus_ring, Metrics::standard().focus_width)
    } else {
        (theme.border, 1)
    };
    let width = Metrics::scale(width, dpi);
    round_box(hdc, rect, radius, width, theme.surface_raised, edge, behind);
}

/// A button's box. The keyboard focus is a ring with a gap, so it shows on a
/// fill of the same colour. `radius` is in device pixels.
#[allow(clippy::too_many_arguments)]
pub fn ringed(
    hdc: gdi::HDC,
    rect: RECT,
    radius: i32,
    focused: bool,
    fill: Rgb,
    edge: Rgb,
    behind: Rgb,
    ring: Rgb,
    dpi: u32,
) {
    let px = |value| Metrics::scale(value, dpi);
    if !focused {
        round_box(hdc, rect, radius, px(1), fill, edge, behind);
        return;
    }
    let width = px(Metrics::standard().focus_width);
    round_box(hdc, rect, radius, width, behind, ring, behind);
    let gap = width + px(1);
    round_box(
        hdc,
        inset(rect, gap),
        radius - gap,
        px(1),
        fill,
        edge,
        behind,
    );
}

/// Draws a shape given as a distance on a 24 by 24 grid (negative inside).
pub fn draw_shape(
    hdc: gdi::HDC,
    rect: RECT,
    color: Rgb,
    behind: Rgb,
    distance: impl Fn(f32, f32) -> f32,
) {
    let size = rect.right - rect.left;
    let unit = 24.0 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let at = |value: i32| (value as f32 + 0.5) * unit;
            let cover = 0.5 - distance(at(x), at(y)) / unit;
            if cover > 0.0 {
                let color = colorref(mix(behind, color, cover.min(1.0)));
                unsafe {
                    gdi::SetPixelV(hdc, rect.left + x, rect.top + y, color);
                }
            }
        }
    }
}

/// On a 24 by 24 grid.
pub type Point = (f32, f32);

/// Half the width of an icon's lines.
pub const PEN: f32 = 0.9;

/// How far a point is from a filled circle; negative inside.
pub fn dot(at: Point, center: Point, radius: f32) -> f32 {
    (at.0 - center.0).hypot(at.1 - center.1) - radius
}

/// A line with round ends.
pub fn line(at: Point, from: Point, to: Point, radius: f32) -> f32 {
    let (x, y) = (to.0 - from.0, to.1 - from.1);
    let along = ((at.0 - from.0) * x + (at.1 - from.1) * y) / (x * x + y * y);
    let along = along.clamp(0.0, 1.0);
    dot(at, (from.0 + x * along, from.1 + y * along), radius)
}

/// Lines from point to point.
pub fn path(at: Point, points: &[Point]) -> f32 {
    points
        .windows(2)
        .map(|pair| line(at, pair[0], pair[1], PEN))
        .fold(f32::MAX, f32::min)
}

/// Part of a circle, `half` radians to each side of the direction `toward`.
pub fn arc(at: Point, center: Point, radius: f32, toward: Point, half: f32) -> f32 {
    let (x, y) = (at.0 - center.0, at.1 - center.1);
    let angle = toward.1.atan2(toward.0);
    let mut off = y.atan2(x) - angle;
    off -= (off / std::f32::consts::TAU).round() * std::f32::consts::TAU;
    let nearest = angle + off.clamp(-half, half);
    let end = (
        center.0 + radius * nearest.cos(),
        center.1 + radius * nearest.sin(),
    );
    dot(at, end, PEN)
}
