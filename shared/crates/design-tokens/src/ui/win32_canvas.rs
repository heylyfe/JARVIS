//! A picture in memory to draw a window on: smooth shapes at any angle, big
//! figures that do not jump about, and no flicker, because the finished
//! picture is copied to the screen in one go.

use super::panel::Mark;
use super::smooth::{inset, mix};
use super::{wide, with_backslashes};
use crate::ui::{colorref, fonts, Metrics, UiTheme};
use crate::{pets, Rgb};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::{Dwm as dwm, Gdi as gdi};
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as input;
use windows_sys::Win32::UI::Shell as shell;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

pub const CENTER: u32 = gdi::DT_CENTER;
pub const LEFT: u32 = gdi::DT_LEFT;
pub const RIGHT: u32 = gdi::DT_RIGHT;

pub struct Canvas {
    pub theme: UiTheme,
    pub dpi: u32,
    /// The whole picture.
    pub all: RECT,
    hdc: gdi::HDC,
    bitmap: gdi::HBITMAP,
    old: gdi::HGDIOBJ,
    pixels: *mut u32,
}

impl Canvas {
    /// `None` when Windows is out of memory for pictures.
    pub fn new(width: i32, height: i32, theme: UiTheme, dpi: u32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        unsafe {
            let hdc = gdi::CreateCompatibleDC(null_mut());
            let mut info: gdi::BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<gdi::BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            // Negative: the first row is the top one.
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut pixels = null_mut();
            let bitmap =
                gdi::CreateDIBSection(hdc, &info, gdi::DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() || pixels.is_null() {
                gdi::DeleteDC(hdc);
                return None;
            }
            let old = gdi::SelectObject(hdc, bitmap);
            gdi::SetBkMode(hdc, gdi::TRANSPARENT as i32);
            Some(Self {
                theme,
                dpi,
                all: RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                },
                hdc,
                bitmap,
                old,
                pixels: pixels.cast(),
            })
        }
    }

    /// A 96-DPI size in this picture's pixels.
    pub fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    /// Blends `color` where `distance` (in pixels, negative inside) says so.
    pub fn shape(&mut self, bounds: RECT, color: Rgb, distance: impl Fn(f32, f32) -> f32) {
        unsafe { gdi::GdiFlush() };
        let width = self.all.right;
        for y in bounds.top.max(0)..bounds.bottom.min(self.all.bottom) {
            for x in bounds.left.max(0)..bounds.right.min(width) {
                let cover = 0.5 - distance(x as f32 + 0.5, y as f32 + 0.5);
                if cover <= 0.0 {
                    continue;
                }
                // Inside the picture: x and y were clipped to it above.
                unsafe {
                    let pixel = self.pixels.add((y * width + x) as usize);
                    let [b, g, r, _] = (*pixel).to_le_bytes();
                    let c = mix(Rgb { r, g, b }, color, cover.min(1.0));
                    *pixel = u32::from_le_bytes([c.b, c.g, c.r, 0]);
                }
            }
        }
    }

    pub fn fill(&mut self, rect: RECT, color: Rgb) {
        super::fill_rect(self.hdc, &rect, color);
    }

    pub fn round(&mut self, rect: RECT, radius: i32, color: Rgb) {
        let (half_w, half_h) = (
            (rect.right - rect.left) as f32 / 2.0,
            (rect.bottom - rect.top) as f32 / 2.0,
        );
        let radius = (radius as f32).min(half_w).min(half_h);
        let center = (rect.left as f32 + half_w, rect.top as f32 + half_h);
        let distance = |x: f32, y: f32| {
            let dx = (x - center.0).abs() - half_w + radius;
            let dy = (y - center.1).abs() - half_h + radius;
            dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
        };
        let RECT {
            left,
            top,
            right,
            bottom,
        } = rect;
        let corner = radius.ceil() as i32;
        if right - left < 2 * corner || bottom - top < 2 * corner {
            return self.shape(rect, color, distance);
        }
        // Only the corners need care. Windows fills the rest far faster.
        let area = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let (inner_left, inner_right) = (left + corner, right - corner);
        let (inner_top, inner_bottom) = (top + corner, bottom - corner);
        self.fill(area(inner_left, top, inner_right, bottom), color);
        self.fill(area(left, inner_top, inner_left, inner_bottom), color);
        self.fill(area(inner_right, inner_top, right, inner_bottom), color);
        for (from, to) in [(left, inner_left), (inner_right, right)] {
            self.shape(area(from, top, to, inner_top), color, distance);
            self.shape(area(from, inner_bottom, to, bottom), color, distance);
        }
    }

    /// A round box with a line around it.
    pub fn boxed(&mut self, rect: RECT, radius: i32, line: i32, fill: Rgb, edge: Rgb) {
        self.round(rect, radius, edge);
        self.round(super::smooth::inset(rect, line), radius - line, fill);
    }

    /// A thick line with round ends, between points in pixels.
    pub fn stroke(&mut self, from: (f32, f32), to: (f32, f32), thick: f32, color: Rgb) {
        let half = thick / 2.0;
        let bounds = RECT {
            left: (from.0.min(to.0) - half - 1.0) as i32,
            top: (from.1.min(to.1) - half - 1.0) as i32,
            right: (from.0.max(to.0) + half + 2.0) as i32,
            bottom: (from.1.max(to.1) + half + 2.0) as i32,
        };
        // `line` cannot measure a line without length.
        let to = if from == to { (to.0 + 0.01, to.1) } else { to };
        self.shape(bounds, color, |x, y| {
            super::smooth::line((x, y), from, to, half)
        });
    }

    pub fn dot(&mut self, center: (f32, f32), radius: f32, color: Rgb) {
        self.stroke(center, center, radius * 2.0, color);
    }

    /// `text` for GDI, without the yen signs of our own font.
    fn letters_of(&self, text: &str, font: gdi::HFONT) -> Vec<u16> {
        if !text.contains('\\') {
            return wide(text);
        }
        let mut face = [0u16; 32];
        let length = unsafe {
            gdi::SelectObject(self.hdc, font);
            gdi::GetTextFaceW(self.hdc, face.len() as i32, face.as_mut_ptr())
        };
        // The length counts the closing zero.
        let face = String::from_utf16_lossy(&face[..(length - 1).max(0) as usize]);
        if face == fonts::UI {
            wide(&with_backslashes(text))
        } else {
            wide(text)
        }
    }

    /// One line of text, cut with dots when it does not fit.
    pub fn text(&mut self, text: &str, mut rect: RECT, font: gdi::HFONT, color: Rgb, align: u32) {
        let text = self.letters_of(text, font);
        let how = gdi::DT_VCENTER | gdi::DT_SINGLELINE | gdi::DT_NOPREFIX | gdi::DT_END_ELLIPSIS;
        unsafe {
            gdi::SelectObject(self.hdc, font);
            gdi::SetTextColor(self.hdc, colorref(color));
            gdi::DrawTextW(self.hdc, text.as_ptr(), -1, &mut rect, align | how);
        }
    }

    /// One line of letters that are all `cell` pixels wide, for ASCII pictures.
    pub fn letters(&mut self, text: &str, at: (i32, i32), cell: i32, font: gdi::HFONT, color: Rgb) {
        let text: Vec<u16> = text.encode_utf16().collect();
        let cells = vec![cell; text.len()];
        let (letters, count) = (text.as_ptr(), text.len() as u32);
        unsafe {
            gdi::SelectObject(self.hdc, font);
            gdi::SetTextColor(self.hdc, colorref(color));
            gdi::ExtTextOutW(
                self.hdc,
                at.0,
                at.1,
                0,
                null(),
                letters,
                count,
                cells.as_ptr(),
            );
        }
    }

    /// Every pixel as `0x00RRGGBB`, the top row first.
    pub fn pixels(&mut self) -> &mut [u32] {
        let count = (self.all.right * self.all.bottom) as usize;
        unsafe {
            gdi::GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels, count)
        }
    }

    /// Text on as many lines as fit.
    pub fn lines(&mut self, text: &str, mut rect: RECT, font: gdi::HFONT, color: Rgb) {
        let text = self.letters_of(text, font);
        // DT_EDITCONTROL leaves out a last line that would be cut in half.
        let how = gdi::DT_WORDBREAK | gdi::DT_NOPREFIX | gdi::DT_EDITCONTROL | gdi::DT_END_ELLIPSIS;
        unsafe {
            gdi::SelectObject(self.hdc, font);
            gdi::SetTextColor(self.hdc, colorref(color));
            gdi::DrawTextW(self.hdc, text.as_ptr(), -1, &mut rect, how);
        }
    }

    /// How high [`Canvas::lines`] needs to be to show all of `text`.
    pub fn lines_height(&self, text: &str, width: i32, font: gdi::HFONT) -> i32 {
        let text = wide(text);
        let how = gdi::DT_WORDBREAK | gdi::DT_NOPREFIX | gdi::DT_EDITCONTROL | gdi::DT_CALCRECT;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: 0,
        };
        unsafe {
            gdi::SelectObject(self.hdc, font);
            gdi::DrawTextW(self.hdc, text.as_ptr(), -1, &mut rect, how);
        }
        rect.bottom
    }

    /// Text on as many lines as it takes, in the middle of `rect`. When it is
    /// too long it starts at the top, like [`Canvas::lines`].
    pub fn lines_centered(&mut self, text: &str, rect: RECT, font: gdi::HFONT, color: Rgb) {
        let text = self.letters_of(text, font);
        let how = gdi::DT_WORDBREAK | gdi::DT_NOPREFIX | gdi::DT_EDITCONTROL | gdi::DT_CENTER;
        let (mut size, mut place) = (rect, rect);
        unsafe {
            gdi::SelectObject(self.hdc, font);
            gdi::SetTextColor(self.hdc, colorref(color));
            gdi::DrawTextW(
                self.hdc,
                text.as_ptr(),
                -1,
                &mut size,
                how | gdi::DT_CALCRECT,
            );
            place.top += ((rect.bottom - size.bottom) / 2).max(0);
            let how = how | gdi::DT_END_ELLIPSIS;
            gdi::DrawTextW(self.hdc, text.as_ptr(), -1, &mut place, how);
        }
    }

    pub fn text_width(&self, text: &str, font: gdi::HFONT) -> i32 {
        let text = self.letters_of(text, font);
        unsafe {
            gdi::SelectObject(self.hdc, font);
            let mut size = zeroed();
            gdi::GetTextExtentPoint32W(self.hdc, text.as_ptr(), text.len() as i32 - 1, &mut size);
            size.cx
        }
    }

    /// Figures in the middle of `rect`, each as wide as the widest, so that a
    /// running clock does not shake.
    pub fn figures(&mut self, text: &str, rect: RECT, font: gdi::HFONT, color: Rgb) {
        let digit = ('0'..='9')
            .map(|digit| self.text_width(digit.encode_utf8(&mut [0; 4]), font))
            .max()
            .unwrap_or(0);
        let widths: Vec<(String, i32)> = text
            .chars()
            .map(|letter| {
                let letter = letter.to_string();
                let own = self.text_width(&letter, font);
                let is_digit = letter.as_bytes()[0].is_ascii_digit();
                (letter, if is_digit { digit } else { own })
            })
            .collect();
        let whole: i32 = widths.iter().map(|(_, width)| width).sum();
        let mut left = (rect.left + rect.right - whole) / 2;
        for (letter, width) in widths {
            // Wider than the figure, so nothing is ever cut.
            let place = RECT {
                left: left - width,
                right: left + 2 * width,
                ..rect
            };
            self.text(&letter, place, font, color, CENTER);
            left += width;
        }
    }

    /// Fills a pastel pill or card and returns the colour for words on it. High
    /// contrast gets a line instead.
    pub fn pastel(&mut self, rect: RECT, radius: i32, name: &str) -> Rgb {
        let (radius, line) = (self.px(radius), self.px(1));
        if self.theme.name == "high-contrast" {
            self.boxed(rect, radius, line, self.theme.background, self.theme.border);
            return self.theme.text;
        }
        self.round(rect, radius, palette(name));
        palette("ink")
    }

    /// Draws a finished picture (`0x00RRGGBB`, top row first) into `rect`.
    pub fn picture(&mut self, rect: RECT, pixels: &[u32], width: i32, height: i32) {
        assert_eq!(pixels.len(), (width * height) as usize);
        unsafe {
            let mut info: gdi::BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<gdi::BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            gdi::SetStretchBltMode(self.hdc, gdi::HALFTONE);
            gdi::SetBrushOrgEx(self.hdc, 0, 0, null_mut());
            gdi::StretchDIBits(
                self.hdc,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                0,
                0,
                width,
                height,
                pixels.as_ptr().cast(),
                &info,
                gdi::DIB_RGB_COLORS,
                gdi::SRCCOPY,
            );
        }
    }

    /// The same with round corners that show what is behind it.
    pub fn round_picture(&mut self, area: RECT, picture: &[u32], size: (i32, i32), radius: i32) {
        let all = self.all;
        let wide = all.right;
        let corners = [
            (area.left, area.top),
            (area.right - radius, area.top),
            (area.left, area.bottom - radius),
            (area.right - radius, area.bottom - radius),
        ];
        let places = move |(left, top): (i32, i32)| {
            (top.max(0)..(top + radius).min(all.bottom))
                .flat_map(move |y| (left.max(0)..(left + radius).min(wide)).map(move |x| (x, y)))
        };
        let pixels = self.pixels();
        let behind: Vec<u32> = corners
            .iter()
            .flat_map(|corner| places(*corner))
            .map(|(x, y)| pixels[(y * wide + x) as usize])
            .collect();
        self.picture(area, picture, size.0, size.1);
        let pixels = self.pixels();
        let round = radius as f32;
        let spots = corners.iter().flat_map(|corner| places(*corner));
        for ((x, y), behind) in spots.zip(behind) {
            let (a, b) = (x as f32 + 0.5, y as f32 + 0.5);
            let near = |at: f32, from: i32, to: i32| {
                (from as f32 + round - at)
                    .max(at - to as f32 + round)
                    .max(0.0)
            };
            let far = near(a, area.left, area.right).hypot(near(b, area.top, area.bottom));
            let cover = (far - round + 0.5).clamp(0.0, 1.0);
            let pixel = &mut pixels[(y * wide + x) as usize];
            *pixel = blend(*pixel, behind, (cover * 256.0) as u32);
        }
    }

    /// A square of `side` pixels of `0xAARRGGBB`, colours multiplied by A, on
    /// top of what is there.
    pub fn see_through(&mut self, left: i32, top: i32, picture: &[u32], side: i32) {
        assert_eq!(picture.len(), (side * side) as usize);
        let all = self.all;
        let pixels = self.pixels();
        for y in top.max(0)..(top + side).min(all.bottom) {
            for x in left.max(0)..(left + side).min(all.right) {
                let new = picture[((y - top) * side + x - left) as usize];
                let pixel = &mut pixels[(y * all.right + x) as usize];
                // What is black here lets through what was there.
                let rest = blend(*pixel, 0, (new >> 24) + (new >> 31));
                *pixel = rest.wrapping_add(new & 0x00FF_FFFF);
            }
        }
    }

    /// An app's or file's own icon, as large as `rect`.
    pub fn icon(&mut self, icon: ui::HICON, rect: RECT) {
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        unsafe {
            let (left, top, how) = (rect.left, rect.top, ui::DI_NORMAL);
            ui::DrawIconEx(self.hdc, left, top, icon, width, height, 0, null_mut(), how);
        }
    }

    /// A round badge, 36 px across.
    pub fn badge(&mut self, center: (i32, i32), color: &str, mark: &Mark, font: gdi::HFONT) {
        let half = self.px(18);
        let rect = RECT {
            left: center.0 - half,
            top: center.1 - half,
            right: center.0 + half,
            bottom: center.1 + half,
        };
        if let Mark::Icon(icon) = mark {
            return self.icon(icon.handle(), inset(rect, self.px(2)));
        }
        if let Mark::Pet(pet) = mark {
            let side = self.px(2);
            let start = |middle: i32| middle - pets::SIZE as i32 * side / 2;
            for (x, y) in (0..pets::SIZE).flat_map(|y| (0..pets::SIZE).map(move |x| (x, y))) {
                if let Some(color) = pet.pixel(false, x, y) {
                    let left = start(center.0) + x as i32 * side;
                    let top = start(center.1) + y as i32 * side;
                    let (right, bottom) = (left + side, top + side);
                    self.fill(
                        RECT {
                            left,
                            top,
                            right,
                            bottom,
                        },
                        color,
                    );
                }
            }
            return;
        }
        let ink = self.pastel(rect, 18, color);
        let one = self.px(1) as f32;
        let (x, y) = (center.0 as f32, center.1 as f32);
        let mut lines = |points: &[(f32, f32)]| {
            for pair in points.windows(2) {
                let at = |point: (f32, f32)| (x + point.0 * one, y + point.1 * one);
                self.stroke(at(pair[0]), at(pair[1]), 2.0 * one, ink);
            }
        };
        match mark {
            Mark::Text(text) => {
                let text: String = text.chars().take(4).collect();
                self.text(&text, rect, font, ink, CENTER);
            }
            // Drawn above, or by the row beside its title.
            Mark::Pet(_) | Mark::Logo(_) | Mark::Icon(_) => {}
            Mark::Check => lines(&[(-6.0, 0.0), (-2.0, 4.0), (6.0, -4.0)]),
            Mark::Plus => {
                lines(&[(-6.0, 0.0), (6.0, 0.0)]);
                lines(&[(0.0, -6.0), (0.0, 6.0)]);
            }
            Mark::Folder => lines(&[
                (-8.0, 6.0),
                (-8.0, -6.0),
                (-3.0, -6.0),
                (-1.0, -3.0),
                (8.0, -3.0),
                (8.0, 6.0),
                (-8.0, 6.0),
            ]),
        }
    }

    /// The sign for searching, 18 px across.
    pub fn magnifier(&mut self, center: (i32, i32), color: Rgb) {
        let one = self.px(1) as f32;
        let (x, y) = (center.0 as f32 - one, center.1 as f32 - one);
        let (radius, half) = (5.5 * one, 0.9 * one);
        let reach = (8.0 * one) as i32;
        let bounds = RECT {
            left: x as i32 - reach,
            top: y as i32 - reach,
            right: x as i32 + reach,
            bottom: y as i32 + reach,
        };
        self.shape(bounds, color, |a, b| {
            ((a - x).hypot(b - y) - radius).abs() - half
        });
        let far = |by: f32| (x + by * one, y + by * one);
        self.stroke(far(4.2), far(8.2), 1.8 * one, color);
    }

    /// A switch, 40 by 22 px.
    pub fn switch(&mut self, center: (i32, i32), on: bool) {
        let theme = self.theme;
        let rect = RECT {
            left: center.0 - self.px(20),
            top: center.1 - self.px(11),
            right: center.0 + self.px(20),
            bottom: center.1 + self.px(11),
        };
        let (fill, edge, knob) = if on {
            (theme.accent_fill, theme.accent_fill, theme.accent_text)
        } else {
            (theme.surface_raised, theme.text_muted, theme.text_muted)
        };
        self.boxed(rect, self.px(11), self.px(1), fill, edge);
        let side = self.px(if on { 9 } else { -9 });
        let at = ((center.0 + side) as f32, center.1 as f32);
        self.dot(at, self.px(7) as f32, knob);
    }

    /// A dashed frame with round corners.
    pub fn dashed(&mut self, rect: RECT, radius: i32, color: Rgb) {
        let (radius, thick) = (self.px(radius) as f32, self.px(1) as f32 * 1.5);
        let (left, top) = (rect.left as f32 + thick, rect.top as f32 + thick);
        let (right, bottom) = (rect.right as f32 - thick, rect.bottom as f32 - thick);
        let (dash, gap) = (self.px(8) as f32, self.px(7) as f32);
        let quarter = radius * std::f32::consts::FRAC_PI_2;
        let (wide, tall) = (right - left - 2.0 * radius, bottom - top - 2.0 * radius);
        if wide <= 0.0 || tall <= 0.0 {
            return;
        }
        let whole = 2.0 * (wide + tall + 2.0 * quarter);
        // The point this far along the frame, clockwise from the top left.
        let point = |far: f32| {
            let mut far = far % whole;
            let sides = [
                ((left + radius, top), (1.0, 0.0), wide),
                ((right, top + radius), (0.0, 1.0), tall),
                ((right - radius, bottom), (-1.0, 0.0), wide),
                ((left, bottom - radius), (0.0, -1.0), tall),
            ];
            for (start, along, length) in sides {
                if far < length {
                    return (start.0 + along.0 * far, start.1 + along.1 * far);
                }
                far -= length;
                if far < quarter {
                    // Turning right around the corner's middle.
                    let end = (start.0 + along.0 * length, start.1 + along.1 * length);
                    let inward = (-along.1, along.0);
                    let turn = far / radius;
                    let (ahead, aside) = (turn.sin() * radius, (1.0 - turn.cos()) * radius);
                    return (
                        end.0 + along.0 * ahead + inward.0 * aside,
                        end.1 + along.1 * ahead + inward.1 * aside,
                    );
                }
                far -= quarter;
            }
            (left + radius, top)
        };
        let count = (whole / (dash + gap)).round().max(1.0);
        for index in 0..count as i32 {
            let from = index as f32 * whole / count;
            self.stroke(point(from), point(from + dash), thick, color);
        }
    }

    /// Three sheets of paper with a title and a hint below, for a page that
    /// has nothing yet.
    pub fn empty_state(
        &mut self,
        area: RECT,
        (title, hint): (&str, &str),
        title_font: gdi::HFONT,
        hint_font: gdi::HFONT,
    ) {
        let theme = self.theme;
        let middle = (area.left + area.right) / 2;
        let pictured = area.bottom - area.top > self.px(190);
        let mut y = (area.top + area.bottom) / 2 - self.px(if pictured { 84 } else { 32 });
        if pictured {
            let center = (middle as f32, (y + self.px(40)) as f32);
            for (color, turn, aside) in [
                ("lilac", -0.3, -26.0),
                ("mint", 0.26, 26.0),
                ("butter", -0.04, 0.0),
            ] {
                let at = (center.0 + aside * self.px(1) as f32, center.1);
                self.sheet(at, (52, 64), turn, color);
            }
            y += self.px(98);
        }
        let line = |top: i32, height: i32| RECT {
            top,
            bottom: top + height,
            left: area.left + 8,
            right: area.right - 8,
        };
        let (tall, low) = (self.px(36), self.px(24));
        self.text(title, line(y, tall), title_font, theme.text, CENTER);
        self.text(
            hint,
            line(y + tall, low),
            hint_font,
            theme.text_muted,
            CENTER,
        );
    }

    /// A small sheet of coloured paper, turned by `turn` (in radians).
    pub fn sheet(&mut self, center: (f32, f32), size: (i32, i32), turn: f32, color: &str) {
        let (half_w, half_h) = (self.px(size.0) as f32 / 2.0, self.px(size.1) as f32 / 2.0);
        let reach = half_w.hypot(half_h) as i32 + 2;
        let bounds = RECT {
            left: center.0 as i32 - reach,
            top: center.1 as i32 - reach,
            right: center.0 as i32 + reach,
            bottom: center.1 as i32 + reach,
        };
        let radius = self.px(8) as f32;
        let (sin, cos) = turn.sin_cos();
        let distance = |grow: f32| {
            move |x: f32, y: f32| {
                let (x, y) = (x - center.0, y - center.1);
                let (x, y) = (x * cos + y * sin, y * cos - x * sin);
                let dx = x.abs() - half_w + radius;
                let dy = y.abs() - half_h + radius;
                dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius - grow
            }
        };
        let plain = self.theme.name == "high-contrast";
        let (background, border) = (self.theme.background, self.theme.border);
        // A thin line of the page around it keeps the sheets apart.
        let line = self.px(2) as f32;
        self.shape(
            bounds,
            if plain { border } else { background },
            distance(line),
        );
        let fill = if plain { background } else { palette(color) };
        self.shape(bounds, fill, distance(0.0));
    }

    pub fn present(&self, hdc: gdi::HDC, left: i32, top: i32) {
        let (width, height) = (self.all.right, self.all.bottom);
        unsafe {
            gdi::BitBlt(hdc, left, top, width, height, self.hdc, 0, 0, gdi::SRCCOPY);
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            gdi::SelectObject(self.hdc, self.old);
            gdi::DeleteObject(self.bitmap);
            gdi::DeleteDC(self.hdc);
        }
    }
}

/// `b` when `part` is 256.
pub fn blend(a: u32, b: u32, part: u32) -> u32 {
    let rest = 256 - part;
    let two = |mask: u32| (((a & mask) * rest + (b & mask) * part) >> 8) & mask;
    two(0x00FF_00FF) | two(0x0000_FF00)
}

/// A colour from the palette by name.
pub fn palette(name: &str) -> Rgb {
    crate::TokenSet::embedded()
        .palette_color(name)
        .unwrap_or(UiTheme::dark().accent)
}

/// How a button stands out from what is around it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// The one thing to do here.
    Primary,
    /// A raised key.
    Soft,
    /// Words only, until the mouse is over it.
    Quiet,
    /// A pastel from the palette, with ink on it.
    Pastel(&'static str),
}

/// Paints a button's face and returns the picture and the colour for its
/// words, or `None` when there is nothing to paint.
pub fn button_face(
    item: &controls::DRAWITEMSTRUCT,
    look: Look,
    radius: i32,
    behind: Rgb,
    theme: UiTheme,
    dpi: u32,
) -> Option<(Canvas, Rgb)> {
    let rect = item.rcItem;
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut canvas = Canvas::new(width, height, theme, dpi)?;
    canvas.fill(canvas.all, behind);
    let is = |state: u32| item.itemState & state != 0;
    let (off, focused) = (
        is(controls::ODS_DISABLED),
        // Windows hides the ring until someone uses the keyboard.
        is(controls::ODS_FOCUS) && !is(controls::ODS_NOFOCUSRECT),
    );
    let pastel = |name: &str| crate::TokenSet::embedded().palette_color(name).ok();
    // High contrast has no pastels: a black key with a white line.
    let look = match look {
        Look::Primary | Look::Pastel(_) if off => Look::Soft,
        Look::Pastel(_) if theme.name == "high-contrast" => Look::Soft,
        look => look,
    };
    let (mut fill, mut edge, mut words) = match look {
        Look::Primary => (theme.accent_fill, theme.accent_fill, theme.accent_text),
        Look::Soft => (theme.surface_raised, theme.border, theme.text),
        Look::Quiet => (behind, behind, theme.text),
        Look::Pastel(name) => {
            let fill = pastel(name).unwrap_or(theme.surface_raised);
            (fill, fill, pastel("ink").unwrap_or(theme.text))
        }
    };
    let toward = if is(controls::ODS_SELECTED) {
        0.16
    } else if is_hot(item.hwndItem) {
        0.07
    } else {
        0.0
    };
    if off {
        words = theme.text_muted;
    } else {
        fill = mix(fill, words, toward);
        edge = mix(edge, words, toward);
    }
    let mut face = canvas.all;
    let mut radius = canvas.px(radius);
    if focused {
        // A ring with a gap, so it shows on a fill of its own colour.
        let (ring, gap) = (
            canvas.px(Metrics::standard().focus_width),
            canvas.px(1).max(1),
        );
        canvas.boxed(face, radius, ring, behind, theme.focus_ring);
        face = super::smooth::inset(face, ring + gap);
        radius -= ring + gap;
    }
    let line = canvas.px(1);
    canvas.boxed(face, radius, line, fill, edge);
    Some((canvas, words))
}

/// The button under the mouse.
static HOT: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(null_mut());

fn is_hot(hwnd: HWND) -> bool {
    HOT.load(Ordering::Relaxed) == hwnd
}

/// Lets a button answer to the mouse being over it.
pub fn watch_mouse(hwnd: HWND) {
    unsafe {
        shell::SetWindowSubclass(hwnd, Some(hot_proc), 1, 0);
    }
}

unsafe extern "system" fn hot_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    match message {
        ui::WM_MOUSEMOVE if !is_hot(hwnd) => {
            HOT.store(hwnd, Ordering::Relaxed);
            let mut track = input::TRACKMOUSEEVENT {
                cbSize: size_of::<input::TRACKMOUSEEVENT>() as u32,
                dwFlags: input::TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            input::TrackMouseEvent(&mut track);
            gdi::InvalidateRect(hwnd, null(), 0);
        }
        controls::WM_MOUSELEAVE => {
            if is_hot(hwnd) {
                HOT.store(null_mut(), Ordering::Relaxed);
            }
            gdi::InvalidateRect(hwnd, null(), 0);
        }
        // The face covers everything; erasing first would only flicker.
        ui::WM_ERASEBKGND => return 1,
        _ => {}
    }
    shell::DefSubclassProc(hwnd, message, wparam, lparam)
}

/// Makes Windows draw a control's scroll bar dark on a dark window.
pub fn theme_scroll_bars(hwnd: HWND, theme: &UiTheme) {
    let bars = wide(if theme.name == "dark" {
        "DarkMode_Explorer"
    } else {
        "Explorer"
    });
    unsafe {
        controls::SetWindowTheme(hwnd, bars.as_ptr(), null());
    }
}

/// Round corners for a window without a title bar. Windows 10 has none.
pub fn round_corners(hwnd: HWND) {
    let round = dwm::DWMWCP_ROUND;
    let what = dwm::DWMWA_WINDOW_CORNER_PREFERENCE as u32;
    unsafe { dwm::DwmSetWindowAttribute(hwnd, what, (&raw const round).cast(), 4) };
}

/// Gives the title bar the window's own colour. Windows 10 only turns it dark.
pub fn blend_title_bar(hwnd: HWND, theme: &UiTheme) {
    let dark = i32::from(theme.name != "light");
    let caption = colorref(theme.background);
    let set = |what: i32, value: *const u32| unsafe {
        dwm::DwmSetWindowAttribute(hwnd, what as u32, value.cast(), 4);
    };
    set(
        dwm::DWMWA_USE_IMMERSIVE_DARK_MODE,
        (&dark as *const i32).cast(),
    );
    set(dwm::DWMWA_CAPTION_COLOR, &caption);
}
