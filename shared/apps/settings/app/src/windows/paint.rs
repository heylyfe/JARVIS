//! What a page looks like: the marks it is made of, and the faces of its
//! buttons, switches, tiles and sliders.

use super::parts::{Face, Part};
use super::{Fonts, Pictures};
use design_tokens::ui::win32::canvas::{self, button_face, Canvas, Look, CENTER, LEFT};
use design_tokens::ui::win32::smooth::inset;
use design_tokens::ui::win32::{self, IconKind};
use design_tokens::ui::{Metrics, UiTheme};
use design_tokens::{pets, Rgb};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

/// The photos are kept this large: enough for the biggest preview.
pub const KEPT: (i32, i32) = (960, 540);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Body,
    Bold,
    Small,
    Head,
    Title,
}

/// One mark on the page, in the page's own pixels.
pub enum Ink {
    Card(RECT),
    Line(RECT),
    /// What the choices beside each other lie on.
    Track(RECT),
    Text(RECT, String, Font, bool),
    Desktop(RECT),
    Lock(RECT),
    Empty(RECT, String, String),
}

pub fn rect(left: i32, top: i32, width: i32, height: i32) -> RECT {
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Everything outside the round corners of `area` gets `color`.
fn cut_corners(paint: &mut Canvas, area: RECT, radius: i32, color: Rgb) {
    let (half_w, half_h) = (
        (area.right - area.left) as f32 / 2.0,
        (area.bottom - area.top) as f32 / 2.0,
    );
    let (x0, y0) = (area.left as f32 + half_w, area.top as f32 + half_h);
    let radius = radius as f32;
    paint.shape(area, color, |x, y| {
        let dx = (x - x0).abs() - half_w + radius;
        let dy = (y - y0).abs() - half_h + radius;
        // Only a corner has both.
        if dx > 0.0 && dy > 0.0 {
            radius - dx.hypot(dy)
        } else {
            1.0
        }
    });
}

pub fn logo(paint: &mut Canvas, kind: IconKind, area: RECT) {
    let icon = win32::app_icon(kind, area.right - area.left);
    paint.icon(icon, area);
    unsafe { ui::DestroyIcon(icon) };
}

pub struct Painter<'a> {
    pub theme: UiTheme,
    pub dpi: u32,
    pub fonts: &'a Fonts,
    pub pictures: &'a Pictures,
}

impl Painter<'_> {
    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    /// The whole page, once. Scrolling only moves it.
    pub fn page(&self, width: i32, height: i32, inks: &[Ink]) -> Option<Canvas> {
        let theme = self.theme;
        let mut paint = Canvas::new(width, height, theme, self.dpi)?;
        paint.fill(paint.all, theme.background);
        let line = self.px(1);
        for ink in inks {
            match ink {
                Ink::Card(area) => paint.boxed(
                    *area,
                    self.px(Metrics::standard().radius_large),
                    line,
                    theme.surface,
                    theme.border,
                ),
                Ink::Track(area) => {
                    paint.boxed(*area, self.px(12), line, theme.background, theme.border);
                }
                Ink::Line(area) => paint.fill(*area, theme.border),
                Ink::Text(area, words, font, muted) => {
                    let color = if *muted { theme.text_muted } else { theme.text };
                    paint.text(words, *area, self.fonts.get(*font), color, LEFT);
                }
                Ink::Desktop(area) => {
                    let shown = self.pictures.shown(false);
                    self.screen(&mut paint, *area, shown, false);
                }
                Ink::Lock(area) => {
                    let shown = self.pictures.shown(true);
                    self.screen(&mut paint, *area, shown, true);
                }
                Ink::Empty(area, title, hint) => {
                    let (title_font, font) =
                        (self.fonts.get(Font::Head), self.fonts.get(Font::Body));
                    paint.empty_state(*area, (title, hint), title_font, font);
                }
            }
        }
        Some(paint)
    }

    /// A small monitor: the picture with a taskbar, or with the lock's clock.
    fn screen(&self, paint: &mut Canvas, area: RECT, picture: Option<&[u32]>, lock: bool) {
        let ink = canvas::palette("ink");
        let (radius, frame) = (self.px(14), self.px(7));
        paint.boxed(area, radius, self.px(1), ink, self.theme.border);
        let glass = inset(area, frame);
        match picture {
            Some(pixels) => paint.picture(glass, pixels, KEPT.0, KEPT.1),
            None => paint.fill(glass, canvas::palette("cobalt")),
        }
        if lock {
            self.clock(paint, glass, picture);
        } else {
            let bar = RECT {
                top: glass.bottom - (glass.bottom - glass.top) / 9,
                ..glass
            };
            paint.fill(bar, ink);
            let apps = [
                "launcher", "explorer", "mail", "calendar", "notepad", "media",
            ];
            let side = (bar.bottom - bar.top) * 7 / 10;
            let step = side * 3 / 2;
            let left = (bar.left + bar.right - step * apps.len() as i32 + step - side) / 2;
            let top = (bar.top + bar.bottom - side) / 2;
            for (index, app) in (0..).zip(apps) {
                let place = rect(left + index * step, top, side, side);
                logo(paint, IconKind::for_app(app), place);
            }
        }
        cut_corners(paint, glass, radius - frame, ink);
    }

    fn clock(&self, paint: &mut Canvas, glass: RECT, picture: Option<&[u32]>) {
        let (width, height) = (glass.right - glass.left, glass.bottom - glass.top);
        // Ink on a light sky, paper on a dark one.
        let light = picture.is_some_and(|pixels| {
            let (wide, high) = (KEPT.0 as usize, KEPT.1 as usize);
            let (rows, columns) = (high / 6..high * 2 / 5, wide * 3 / 8..wide * 5 / 8);
            let spots = rows
                .step_by(8)
                .flat_map(|y| columns.clone().step_by(8).map(move |x| (x, y)));
            let (mut sum, mut count) = (0, 0);
            for (x, y) in spots {
                let [_, r, g, b] = pixels[y * wide + x].to_be_bytes();
                sum += (u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b)) / 10;
                count += 1;
            }
            sum / count > 140
        });
        let color = canvas::palette(if light { "ink" } else { "paper" });
        let (_, minute, _) = win32::wall_clock();
        let (large, small) = (
            win32::create_font(96, height / 5, true),
            win32::create_font(96, (height / 14).max(self.px(9)), true),
        );
        let time = rect(glass.left, glass.top + height / 6, width, height / 4);
        let words = format!("{}:{:02}", minute / 60, minute % 60);
        paint.text(&words, time, large, color, CENTER);
        let date = rect(glass.left, time.bottom, width, height / 9);
        paint.text(&super::frame::today(), date, small, color, CENTER);
        for font in [large, small] {
            unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(font) };
        }
    }

    /// The face of one part, for `WM_DRAWITEM`.
    pub fn part(&self, item: &controls::DRAWITEMSTRUCT, part: &Part) {
        let behind = if part.on_card {
            self.theme.surface
        } else {
            self.theme.background
        };
        let theme = self.theme;
        let radius = Metrics::standard().radius;
        let (look, radius) = match part.face {
            Face::Button(look) => (look, 18),
            Face::Link => (Look::Soft, 18),
            Face::Menu | Face::Model(..) => (Look::Soft, radius),
            Face::Segment if part.on => (Look::Primary, 9),
            Face::Segment => (Look::Quiet, 9),
            Face::Switch | Face::Words => (Look::Quiet, 14),
            Face::Tile(_) | Face::Pet(_) => (Look::Soft, radius),
            Face::Picture(_) | Face::Plus => (Look::Quiet, radius),
        };
        let behind_it = match part.face {
            Face::Segment => theme.background,
            _ => behind,
        };
        let Some((mut paint, words)) = button_face(item, look, radius, behind_it, theme, self.dpi)
        else {
            return;
        };
        let all = paint.all;
        let focused = item.itemState & controls::ODS_FOCUS != 0
            && item.itemState & controls::ODS_NOFOCUSRECT == 0;
        match &part.face {
            Face::Switch => {
                let at = (all.right - self.px(24), all.bottom / 2);
                paint.switch(at, part.on);
            }
            Face::Button(_) => {
                paint.text(&part.label, all, self.fonts.get(Font::Bold), words, CENTER);
            }
            Face::Segment => {
                let font = if part.on { Font::Bold } else { Font::Body };
                paint.text(&part.label, all, self.fonts.get(font), words, CENTER);
            }
            Face::Words => {
                let color = if item.itemState & controls::ODS_DISABLED != 0 {
                    theme.text_muted
                } else {
                    theme.accent
                };
                paint.text(&part.label, all, self.fonts.get(Font::Body), color, CENTER);
            }
            Face::Link => {
                let area = RECT {
                    left: self.px(14),
                    right: all.right - self.px(30),
                    ..all
                };
                paint.text(&part.label, area, self.fonts.get(Font::Body), words, LEFT);
                // An arrow that leaves this window.
                let one = self.px(1) as f32;
                let (x, y) = ((all.right - self.px(20)) as f32, all.bottom as f32 / 2.0);
                let mut line = |a: (f32, f32), b: (f32, f32)| {
                    let at = |p: (f32, f32)| (x + p.0 * one, y + p.1 * one);
                    paint.stroke(at(a), at(b), 1.6 * one, theme.text_muted);
                };
                line((-4.0, 4.0), (4.0, -4.0));
                line((-2.0, -4.0), (4.0, -4.0));
                line((4.0, -4.0), (4.0, 2.0));
            }
            Face::Menu | Face::Model(..) => {
                let mut left = self.px(14);
                if let Face::Model(pick, engine) = &part.face {
                    let side = self.px(18);
                    let logo = rect(left, (all.bottom - side) / 2, side, side);
                    let font = self.fonts.get(Font::Small);
                    super::picker::mark(&mut paint, logo, pick, engine, font);
                    left = logo.right + self.px(10);
                }
                let area = RECT {
                    left,
                    right: all.right - self.px(30),
                    ..all
                };
                paint.text(&part.label, area, self.fonts.get(Font::Body), words, LEFT);
                let center = ((all.right - self.px(18)) as f32, all.bottom as f32 / 2.0);
                chevron(&mut paint, center, (0.0, 1.0), theme.text_muted);
            }
            Face::Tile(number) => self.tile(&mut paint, *number, part, words),
            Face::Pet(pet) => {
                if let Some(pet) = pet {
                    let side = self.px(3);
                    let left = (all.right - pets::SIZE as i32 * side) / 2;
                    let top = self.px(8);
                    for y in 0..pets::SIZE {
                        for x in 0..pets::SIZE {
                            if let Some(color) = pet.pixel(false, x, y) {
                                let (x, y) = (left + x as i32 * side, top + y as i32 * side);
                                paint.fill(rect(x, y, side, side), color);
                            }
                        }
                    }
                }
                let name = RECT {
                    top: if pet.is_some() { self.px(58) } else { 0 },
                    bottom: all.bottom - if pet.is_some() { self.px(6) } else { 0 },
                    ..inset(all, self.px(4))
                };
                paint.text(
                    &part.label,
                    name,
                    self.fonts.get(Font::Small),
                    words,
                    CENTER,
                );
            }
            Face::Picture(index) => {
                paint.fill(all, behind);
                match self.pictures.all[*index].pixels.as_deref() {
                    Some(pixels) => paint.picture(all, pixels, KEPT.0, KEPT.1),
                    None => paint.fill(all, theme.background),
                }
                let round = self.px(radius);
                if part.on || focused {
                    let color = if focused {
                        theme.focus_ring
                    } else {
                        theme.accent
                    };
                    self.ring(&mut paint, color, behind, round);
                }
                cut_corners(&mut paint, all, round, behind);
            }
            Face::Plus => {
                paint.dashed(inset(all, self.px(1)), radius, theme.text_muted);
                let middle = (
                    all.right as f32 / 2.0,
                    all.bottom as f32 / 2.0 - self.px(8) as f32,
                );
                let arm = self.px(7) as f32;
                let thick = self.px(2) as f32;
                let (x, y) = middle;
                paint.stroke((x - arm, y), (x + arm, y), thick, theme.accent);
                paint.stroke((x, y - arm), (x, y + arm), thick, theme.accent);
                let area = RECT {
                    top: all.bottom / 2 + self.px(4),
                    ..all
                };
                paint.text(
                    &part.label,
                    area,
                    self.fonts.get(Font::Small),
                    theme.text,
                    CENTER,
                );
            }
        }
        let chosen = part.on && matches!(part.face, Face::Tile(_) | Face::Pet(_));
        if chosen && !focused {
            self.outline(&mut paint, theme.accent);
        }
        paint.present(item.hDC, item.rcItem.left, item.rcItem.top);
    }

    /// A line and a gap over the edge of a picture.
    fn ring(&self, paint: &mut Canvas, color: Rgb, gap: Rgb, radius: i32) {
        for (from, width, color) in [(0, 3, color), (3, 2, gap)] {
            self.band(paint, self.px(from), self.px(width), radius, color);
        }
    }

    fn outline(&self, paint: &mut Canvas, color: Rgb) {
        self.band(
            paint,
            0,
            self.px(2),
            self.px(Metrics::standard().radius),
            color,
        );
    }

    fn band(&self, paint: &mut Canvas, from: i32, width: i32, radius: i32, color: Rgb) {
        let area = inset(paint.all, from);
        let (half_w, half_h) = (
            (area.right - area.left) as f32 / 2.0,
            (area.bottom - area.top) as f32 / 2.0,
        );
        let center = (area.left as f32 + half_w, area.top as f32 + half_h);
        let (radius, half) = ((radius - from).max(1) as f32, width as f32 / 2.0);
        paint.shape(area, color, |x, y| {
            let dx = (x - center.0).abs() - half_w + radius;
            let dy = (y - center.1).abs() - half_h + radius;
            let edge = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
            (edge + half).abs() - half
        });
    }

    /// Light, dark, or both.
    fn tile(&self, paint: &mut Canvas, number: usize, part: &Part, words: Rgb) {
        let all = paint.all;
        let height = self.px(44);
        let small = rect(self.px(12), (all.bottom - height) / 2, self.px(76), height);
        let (light, dark) = (UiTheme::light(), UiTheme::dark());
        let left = if number == 1 { dark } else { light };
        let right = if number == 0 { light } else { dark };
        paint.fill(small, left.background);
        let middle = (small.left + small.right) / 2;
        paint.fill(
            RECT {
                left: middle,
                ..small
            },
            right.background,
        );
        let card = rect(
            small.left + self.px(8),
            small.top + self.px(12),
            self.px(26),
            self.px(22),
        );
        paint.boxed(card, self.px(5), self.px(1), left.surface, left.border);
        let dot = rect(
            small.right - self.px(24),
            small.bottom - self.px(14),
            self.px(16),
            self.px(6),
        );
        paint.round(dot, self.px(3), right.accent_fill);
        let face = if self.theme.name == "high-contrast" {
            self.theme.background
        } else {
            self.theme.surface_raised
        };
        cut_corners(paint, small, self.px(8), face);
        let area = RECT {
            left: small.right + self.px(12),
            right: all.right - self.px(8),
            ..all
        };
        let (font, color) = if part.on {
            (Font::Bold, self.theme.accent)
        } else {
            (Font::Body, words)
        };
        paint.text(&part.label, area, self.fonts.get(font), color, LEFT);
    }

    /// A trackbar, drawn whole so that it does not flicker.
    pub fn slider(&self, draw: &controls::NMCUSTOMDRAW, slider: HWND, focused: bool) {
        let (mut all, mut thumb) = (RECT::default(), RECT::default());
        unsafe {
            ui::GetClientRect(slider, &mut all);
            let to = &raw mut thumb as isize;
            ui::SendMessageW(slider, controls::TBM_GETTHUMBRECT, 0, to);
        }
        let theme = self.theme;
        let Some(mut paint) = Canvas::new(all.right, all.bottom, theme, self.dpi) else {
            return;
        };
        paint.fill(all, theme.surface);
        let half = self.px(3);
        let (x, y) = ((thumb.left + thumb.right) / 2, all.bottom / 2);
        let track = RECT {
            left: self.px(4),
            top: y - half,
            right: all.right - self.px(4),
            bottom: y + half,
        };
        paint.round(track, half, theme.border);
        paint.round(RECT { right: x, ..track }, half, theme.accent_fill);
        let at = (x as f32, y as f32);
        let reach = self.px(9) as f32;
        if focused {
            paint.dot(at, reach + self.px(2) as f32, theme.focus_ring);
        }
        paint.dot(at, reach, theme.accent_fill);
        paint.dot(at, reach - self.px(5) as f32, theme.accent_text);
        paint.present(draw.hdc, 0, 0);
    }
}

/// Two short lines that point one way: `(0, 1)` is down.
pub fn chevron(paint: &mut Canvas, center: (f32, f32), toward: (f32, f32), color: Rgb) {
    let one = paint.px(1) as f32;
    let tip = (
        center.0 + toward.0 * 2.5 * one,
        center.1 + toward.1 * 2.5 * one,
    );
    for side in [-1.0, 1.0] {
        let end = (
            tip.0 - toward.0 * 5.0 * one + side * toward.1 * 5.0 * one,
            tip.1 - toward.1 * 5.0 * one + side * toward.0 * 5.0 * one,
        );
        paint.stroke(tip, end, 1.8 * one, color);
    }
}
