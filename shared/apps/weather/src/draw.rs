//! Everything the window paints itself.

use design_tokens::ui::win32::fill_rect;
use design_tokens::ui::win32::smooth::{
    arc, dot, draw_shape, inset, line, mix, path, round_box, Point, PEN,
};
use design_tokens::ui::{colorref, UiTheme};
use design_tokens::{Rgb, TokenSet};
use std::ptr::null_mut;
use weather_core::{clock, day_name, degrees, percent, sky, wind, Day, Forecast, Hour, Sky};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::UI::Controls as controls;

const CARD_RADIUS: i32 = 20;
const RADIUS: i32 = 12;
pub const CENTER: u32 = gdi::DT_CENTER;
pub const LEFT: u32 = gdi::DT_LEFT;
pub const RIGHT: u32 = gdi::DT_RIGHT;

#[derive(Clone, Copy)]
pub struct Fonts {
    pub body: gdi::HFONT,
    pub bold: gdi::HFONT,
    pub small: gdi::HFONT,
    pub title: gdi::HFONT,
    pub huge: gdi::HFONT,
}

pub struct Painter {
    pub theme: UiTheme,
    pub dpi: u32,
    pub fonts: Fonts,
}

/// The line icon of a kind of weather, as a distance on a 24 by 24 grid.
fn icon(sky: Sky, at: Point) -> f32 {
    let sun = |center: Point, radius: f32, rays: f32| {
        let mut shape = dot(at, center, radius).abs() - PEN;
        for step in 0..8 {
            let (y, x) = (step as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            let on = |far: f32| (center.0 + x * far, center.1 + y * far);
            shape = shape.min(line(at, on(radius + 3.0), on(radius + 3.0 + rays), PEN));
        }
        shape
    };
    // The outline around three circles and what lies between them.
    let cloud = |down: f32| {
        let at = (at.0, at.1 - down);
        dot(at, (8.0, 14.0), 4.2)
            .min(dot(at, (13.0, 10.5), 5.2))
            .min(dot(at, (17.3, 14.6), 3.6))
            .min(line(at, (8.0, 15.2), (17.3, 15.2), 3.0))
    };
    let drops = |drops: &[Point]| {
        let drop = |from: &Point| line(at, *from, (from.0 - 1.2, from.1 + 3.4), PEN);
        drops.iter().map(drop).fold(f32::MAX, f32::min)
    };
    match sky {
        Sky::Clear => sun((12.0, 12.0), 4.2, 1.8),
        Sky::Partly => {
            // A smaller cloud, low enough to leave half the sun.
            let small = |at: Point| {
                dot(at, (6.8, 16.6), 3.4)
                    .min(dot(at, (11.0, 14.2), 4.0))
                    .min(dot(at, (14.4, 17.1), 2.9))
                    .min(line(at, (6.8, 17.6), (14.4, 17.6), 2.4))
            };
            let cloud = small(at);
            sun((15.8, 8.2), 3.4, 1.2)
                .max(-(cloud - 1.6))
                .min(cloud.abs() - PEN)
        }
        Sky::Cloudy => cloud(0.0).abs() - PEN,
        Sky::Fog => path(at, &[(4.0, 7.0), (16.0, 7.0)])
            .min(path(at, &[(8.0, 12.0), (20.0, 12.0)]))
            .min(path(at, &[(4.0, 17.0), (16.0, 17.0)])),
        Sky::Rain => {
            (cloud(-3.0).abs() - PEN).min(drops(&[(8.6, 18.4), (13.1, 18.4), (17.6, 18.4)]))
        }
        Sky::Snow => [(8.0, 19.2), (12.8, 21.2), (17.4, 19.2)]
            .into_iter()
            .map(|flake| dot(at, flake, 1.3))
            .fold(cloud(-3.0).abs() - PEN, f32::min),
        Sky::Thunder => {
            let bolt = path(
                at,
                &[(13.6, 13.0), (10.6, 17.4), (14.0, 17.4), (11.0, 22.0)],
            );
            (cloud(-3.0).abs() - PEN).max(-(bolt - 1.4)).min(bolt)
        }
    }
}

/// The small icons beside the three facts.
#[derive(Clone, Copy)]
enum Fact {
    Wind,
    Humidity,
    Sun,
}

fn fact_icon(fact: Fact, at: Point) -> f32 {
    match fact {
        Fact::Wind => path(at, &[(3.5, 9.0), (13.0, 9.0)])
            .min(arc(at, (13.0, 6.2), 2.8, (1.0, 0.0), 1.57))
            .min(path(at, &[(3.5, 13.5), (17.0, 13.5)]))
            .min(arc(at, (17.0, 16.3), 2.8, (1.0, 0.0), 1.57))
            .min(path(at, &[(3.5, 18.0), (10.0, 18.0)])),
        Fact::Humidity => {
            // A drop: a circle and the straight sides up to its point.
            let round = dot(at, (12.0, 14.6), 5.6);
            let side = (at.0 - 12.0).abs() * 0.86 - (at.1 - 3.6) * 0.51;
            let point = side.max(at.1 - 11.8).max(3.6 - at.1);
            round.min(point).abs() - PEN
        }
        Fact::Sun => arc(at, (12.0, 16.0), 4.6, (0.0, -1.0), 1.57)
            .min(path(at, &[(3.5, 19.5), (20.5, 19.5)]))
            .min(path(at, &[(12.0, 5.0), (12.0, 7.6)]))
            .min(path(at, &[(4.8, 9.2), (6.4, 10.8)]))
            .min(path(at, &[(19.2, 9.2), (17.6, 10.8)])),
    }
}

/// Paints into memory first, so nothing flickers.
pub fn buffered(hdc: gdi::HDC, rect: RECT, paint: impl FnOnce(gdi::HDC)) {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    unsafe {
        let memory = gdi::CreateCompatibleDC(hdc);
        let bitmap = gdi::CreateCompatibleBitmap(hdc, width, height);
        let old = gdi::SelectObject(memory, bitmap);
        gdi::SetViewportOrgEx(memory, -rect.left, -rect.top, null_mut());
        paint(memory);
        let (x, y) = (rect.left, rect.top);
        gdi::BitBlt(hdc, x, y, width, height, memory, x, y, gdi::SRCCOPY);
        gdi::SelectObject(memory, old);
        gdi::DeleteObject(bitmap);
        gdi::DeleteDC(memory);
    }
}

/// The picture for a card, ready to show, with its corners rounded off.
pub struct Picture {
    pub key: (i32, i32, Sky, bool, Rgb),
    pixels: Vec<u32>,
}

impl Picture {
    pub fn new(key: (i32, i32, Sky, bool, Rgb), radius: i32) -> Self {
        let (width, height, sky, night, behind) = key;
        let mut pixels = weather_core::print::paint(width as usize, height as usize, sky, night);
        let r = radius as f32;
        for y in 0..radius {
            for x in 0..radius {
                let far = (r - x as f32 - 0.5).hypot(r - y as f32 - 0.5);
                let cover = (r - far + 0.5).clamp(0.0, 1.0);
                for px in [x, width - 1 - x] {
                    for py in [y, height - 1 - y] {
                        let pixel = &mut pixels[(py * width + px) as usize];
                        let [b, g, r, _] = pixel.to_le_bytes();
                        let Rgb { r, g, b } = mix(behind, Rgb { r, g, b }, cover);
                        *pixel = u32::from_le_bytes([b, g, r, 0]);
                    }
                }
            }
        }
        Self { key, pixels }
    }

    pub fn show(&self, hdc: gdi::HDC, left: i32, top: i32) {
        let (width, height, ..) = self.key;
        let info = gdi::BITMAPINFO {
            bmiHeader: gdi::BITMAPINFOHEADER {
                biSize: size_of::<gdi::BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Rows from top to bottom.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let bits = self.pixels.as_ptr().cast();
        let (w, h) = (width as u32, height as u32);
        unsafe {
            gdi::SetDIBitsToDevice(
                hdc,
                left,
                top,
                w,
                h,
                0,
                0,
                0,
                h,
                bits,
                &info,
                gdi::DIB_RGB_COLORS,
            );
        }
    }
}

impl Painter {
    /// `Metrics::scale` stops at 96 DPI; this window shrinks further to fit a
    /// small screen.
    pub fn px(&self, value: i32) -> i32 {
        (value * self.dpi as i32 + 48).div_euclid(96)
    }

    /// A box in 96-DPI pixels, counted from the corner of `from`.
    pub fn part(&self, from: RECT, left: i32, top: i32, width: i32, height: i32) -> RECT {
        RECT {
            left: from.left + self.px(left),
            top: from.top + self.px(top),
            right: from.left + self.px(left + width),
            bottom: from.top + self.px(top + height),
        }
    }

    pub fn text(
        &self,
        hdc: gdi::HDC,
        text: &str,
        mut rect: RECT,
        font: gdi::HFONT,
        color: Rgb,
        align: u32,
    ) {
        let text: Vec<u16> = text.encode_utf16().collect();
        if text.is_empty() {
            return;
        }
        let how =
            align | gdi::DT_VCENTER | gdi::DT_SINGLELINE | gdi::DT_NOPREFIX | gdi::DT_END_ELLIPSIS;
        unsafe {
            let old = gdi::SelectObject(hdc, font);
            gdi::SetBkMode(hdc, gdi::TRANSPARENT as i32);
            gdi::SetTextColor(hdc, colorref(color));
            gdi::DrawTextW(hdc, text.as_ptr(), text.len() as i32, &mut rect, how);
            gdi::SelectObject(hdc, old);
        }
    }

    fn width(&self, hdc: gdi::HDC, text: &str, font: gdi::HFONT) -> i32 {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = Default::default();
        unsafe {
            let old = gdi::SelectObject(hdc, font);
            gdi::GetTextExtentPoint32W(hdc, text.as_ptr(), text.len() as i32, &mut size);
            gdi::SelectObject(hdc, old);
        }
        size.cx
    }

    /// Temperature wears rose, rain the accent; high contrast keeps its own.
    fn warm(&self) -> Rgb {
        if self.theme.name == "high-contrast" {
            return self.theme.text;
        }
        let rose = TokenSet::embedded().palette_color("rose");
        rose.unwrap_or(self.theme.text)
    }

    pub fn card(&self, hdc: gdi::HDC, rect: RECT) {
        let (radius, edge) = (self.px(CARD_RADIUS), self.px(1));
        let theme = &self.theme;
        let (fill, line, behind) = (theme.surface, theme.border, theme.background);
        round_box(hdc, rect, radius, edge, fill, line, behind);
    }

    /// The box around the city.
    pub fn field(&self, hdc: gdi::HDC, rect: RECT, focused: bool) {
        let theme = &self.theme;
        let (edge, width) = if focused {
            (theme.focus_ring, 2)
        } else {
            (theme.border, 1)
        };
        let (radius, width) = (self.px(RADIUS), self.px(width));
        let (fill, behind) = (theme.surface_raised, theme.background);
        round_box(hdc, rect, radius, width, fill, edge, behind);
    }

    fn focus(&self, item: &controls::DRAWITEMSTRUCT, behind: Rgb) {
        fill_rect(item.hDC, &item.rcItem, behind);
        if item.itemState & controls::ODS_FOCUS != 0 {
            let ring = self.theme.focus_ring;
            let (radius, width) = (self.px(RADIUS), self.px(2));
            round_box(item.hDC, item.rcItem, radius, width, behind, ring, behind);
        }
    }

    pub fn primary(&self, item: &controls::DRAWITEMSTRUCT, label: &str) {
        let theme = &self.theme;
        self.focus(item, theme.background);
        let mut fill = theme.accent_fill;
        if item.itemState & controls::ODS_SELECTED != 0 {
            fill = mix(fill, theme.background, 0.2);
        }
        // Room for the focus ring, so that nothing moves when it shows.
        let face = inset(item.rcItem, self.px(4));
        let (radius, behind) = (self.px(RADIUS - 4), theme.background);
        round_box(item.hDC, face, radius, 0, fill, fill, behind);
        let color = theme.accent_text;
        self.text(item.hDC, label, face, self.fonts.bold, color, CENTER);
    }

    /// Words only, for a quiet action.
    pub fn link(&self, item: &controls::DRAWITEMSTRUCT, label: &str, small: bool) {
        self.focus(item, self.theme.background);
        let color = if item.itemState & controls::ODS_DISABLED != 0 {
            self.theme.text_muted
        } else {
            self.theme.accent
        };
        let font = if small {
            self.fonts.small
        } else {
            self.fonts.body
        };
        let (mut words, mut align) = (item.rcItem, CENTER);
        if small {
            words.left += self.px(8);
            align = LEFT;
        }
        self.text(item.hDC, label, words, font, color, align);
    }

    /// One of several cities with the same name.
    pub fn choice(&self, item: &controls::DRAWITEMSTRUCT, name: &str, rest: &str) {
        let theme = &self.theme;
        self.focus(item, theme.surface);
        let pressed = item.itemState & controls::ODS_SELECTED != 0;
        let fill = if pressed {
            theme.surface
        } else {
            theme.surface_raised
        };
        let face = inset(item.rcItem, self.px(4));
        let (radius, edge) = (self.px(RADIUS - 4), self.px(1));
        let (hdc, line, behind) = (item.hDC, theme.border, theme.surface);
        round_box(hdc, face, radius, edge, fill, line, behind);
        let mut words = inset(face, self.px(12));
        (words.top, words.bottom) = (face.top, face.bottom);
        self.text(hdc, name, words, self.fonts.bold, theme.text, LEFT);
        words.left += self.width(hdc, name, self.fonts.bold) + self.px(12);
        self.text(hdc, rest, words, self.fonts.body, theme.text_muted, LEFT);
    }

    /// Under the picture: the weather right now.
    pub fn now(&self, hdc: gdi::HDC, all: RECT, forecast: &Forecast) {
        let (theme, fonts, now) = (&self.theme, &self.fonts, &forecast.now);
        fill_rect(hdc, &all, theme.surface);
        let temperature = degrees(now.temperature);
        let place = self.part(all, 4, 0, 160, 68);
        self.text(hdc, &temperature, place, fonts.huge, theme.text, LEFT);
        let left = place.left + self.width(hdc, &temperature, fonts.huge) + self.px(16);
        let beside = |top: i32, height: i32| RECT {
            left,
            right: all.right,
            ..self.part(all, 0, top, 0, height)
        };
        let words = sky(now.code).1;
        self.text(hdc, words, beside(8, 28), fonts.title, theme.text, LEFT);
        let feels = format!("Feels like {}", degrees(now.feels_like));
        let muted = theme.text_muted;
        self.text(hdc, &feels, beside(38, 20), fonts.body, muted, LEFT);
        let line = self.part(all, 4, 76, 372, 24);
        self.text(hdc, &forecast.advice(), line, fonts.bold, theme.text, LEFT);

        let mut facts = vec![
            (Fact::Wind, wind(now.wind)),
            (Fact::Humidity, percent(now.humidity)),
        ];
        facts.extend(forecast.sun().map(|sun| (Fact::Sun, sun)));
        let mut left = 4;
        for (fact, words) in facts {
            let place = self.part(all, left, 112, 20, 20);
            draw_shape(hdc, place, muted, theme.surface, |x, y| {
                fact_icon(fact, (x, y))
            });
            let place = self.part(all, left + 26, 110, 130, 24);
            self.text(hdc, &words, place, fonts.body, theme.text, LEFT);
            left += if matches!(fact, Fact::Wind) { 118 } else { 98 };
        }
    }

    /// The temperature as a line, with the chance of rain in bars under it.
    pub fn hours(&self, hdc: gdi::HDC, all: RECT, forecast: &Forecast) {
        let (theme, fonts, hours) = (&self.theme, &self.fonts, &forecast.hours);
        fill_rect(hdc, &all, theme.surface);
        let title = self.part(all, 0, 0, 200, 24);
        self.text(hdc, "Next 24 hours", title, fonts.bold, theme.text, LEFT);
        if let Some(chance) = forecast.top_rain_chance() {
            let words = format!("Rain chance up to {}", percent(chance));
            let place = self.part(all, 180, 0, 196, 24);
            let color = theme.text_muted;
            self.text(hdc, &words, place, fonts.small, color, RIGHT);
            let key = self.px(8);
            let left = place.right - self.width(hdc, &words, fonts.small) - self.px(14);
            let top = (place.top + place.bottom - key) / 2;
            let key = RECT {
                left,
                top,
                right: left + key,
                bottom: top + key,
            };
            fill_rect(hdc, &key, theme.accent);
        }

        let steps = (hours.len() - 1) as f32;
        let (first, last) = (all.left + self.px(20), all.right - self.px(20));
        let across = |index: f32| first as f32 + (last - first) as f32 * index / steps;
        let (top, bottom) = (all.top + self.px(58), all.top + self.px(90));
        let temperatures = || hours.iter().map(|hour| hour.temperature);
        let low = temperatures().fold(f64::MAX, f64::min);
        let high = temperatures().fold(f64::MIN, f64::max);
        // A calm day stays a calm line: at least 6 degrees fill the height.
        let (middle, span) = ((low + high) / 2.0, (high - low).max(6.0));
        let height = |hour: &Hour| {
            let up = (hour.temperature - middle) / span;
            (top + bottom) as f32 / 2.0 - (bottom - top) as f32 * up as f32
        };

        let ground = all.top + self.px(138);
        let gap = self.px(1).max(1);
        for (index, hour) in hours.iter().enumerate().skip(1) {
            let chance = hour.rain_chance.unwrap_or(0.0) as f32 / 100.0;
            let bar = RECT {
                left: across(index as f32 - 1.0).round() as i32 + gap,
                top: ground - (self.px(36) as f32 * chance).round() as i32,
                right: across(index as f32).round() as i32 - gap,
                bottom: ground,
            };
            fill_rect(hdc, &bar, theme.accent);
        }
        let rule = RECT {
            top: ground,
            bottom: ground + self.px(1),
            ..all
        };
        fill_rect(hdc, &rule, theme.border);

        let points: Vec<Point> = hours
            .iter()
            .enumerate()
            .map(|(index, hour)| (across(index as f32), height(hour)))
            .collect();
        self.curve(hdc, &points);
        for (index, hour) in hours.iter().enumerate().step_by(3) {
            let x = points[index].0 as i32;
            let around = |top: i32, height: i32| RECT {
                left: x - self.px(23),
                right: x + self.px(23),
                top,
                bottom: top + self.px(height),
            };
            let over = around(points[index].1 as i32 - self.px(24), 20);
            let words = degrees(hour.temperature);
            self.text(hdc, &words, over, fonts.body, theme.text, CENTER);
            let words = if index == 0 { "Now" } else { clock(&hour.time) };
            let under = around(ground + self.px(4), 18);
            self.text(hdc, words, under, fonts.small, theme.text_muted, CENTER);
        }
    }

    fn curve(&self, hdc: gdi::HDC, points: &[Point]) {
        let color = self.warm();
        let half = self.px(2) as f32 / 2.0;
        for pair in points.windows(2) {
            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
            for x in (ax - half - 1.0) as i32..=(bx + half + 1.0) as i32 {
                for y in (ay.min(by) - half - 1.0) as i32..=(ay.max(by) + half + 1.0) as i32 {
                    let at = (x as f32 + 0.5, y as f32 + 0.5);
                    let cover = (0.5 - line(at, pair[0], pair[1], half)).clamp(0.0, 1.0);
                    if cover > 0.0 {
                        unsafe {
                            let [r, g, b, _] = gdi::GetPixel(hdc, x, y).to_le_bytes();
                            let mixed = mix(Rgb { r, g, b }, color, cover);
                            gdi::SetPixelV(hdc, x, y, colorref(mixed));
                        }
                    }
                }
            }
        }
    }

    /// One day; `week` is the lowest and highest temperature of all days.
    pub fn day(&self, hdc: gdi::HDC, all: RECT, index: usize, day: &Day, week: (f64, f64)) {
        let (theme, fonts) = (&self.theme, &self.fonts);
        fill_rect(hdc, &all, theme.surface);
        let cell = |left: i32, width: i32| RECT {
            bottom: all.bottom,
            ..self.part(all, left, 0, width, 0)
        };
        let font = if index == 0 { fonts.bold } else { fonts.body };
        let name = day_name(index, &day.date);
        self.text(hdc, name, cell(0, 52), font, theme.text, LEFT);
        let middle = (all.top + all.bottom) / 2;
        let size = self.px(24);
        let left = all.left + self.px(58);
        let place = RECT {
            left,
            top: middle - size / 2,
            right: left + size,
            bottom: middle - size / 2 + size,
        };
        let kind = sky(day.code).0;
        draw_shape(hdc, place, theme.text, theme.surface, |x, y| {
            icon(kind, (x, y))
        });
        if let Some(chance) = day.rain_chance {
            // Rain wears its colour as a mark; the number stays readable.
            let words = percent(chance);
            let color = if chance >= 40.0 {
                theme.text
            } else {
                theme.text_muted
            };
            self.text(hdc, &words, cell(92, 40), fonts.small, color, RIGHT);
        }
        let low = degrees(day.low);
        self.text(
            hdc,
            &low,
            cell(140, 40),
            fonts.body,
            theme.text_muted,
            RIGHT,
        );
        let high = degrees(day.high);
        self.text(hdc, &high, cell(336, 40), fonts.body, theme.text, RIGHT);

        let half = self.px(3);
        let track = RECT {
            top: middle - half,
            bottom: middle + half,
            ..cell(194, 138)
        };
        let behind = theme.surface;
        // High contrast has one line colour, which the bar needs for itself.
        let quiet = if theme.name == "high-contrast" {
            theme.surface
        } else {
            theme.border
        };
        round_box(hdc, track, half, 0, quiet, quiet, behind);
        let wide = f64::from(track.right - track.left - 2 * half);
        let at = |value: f64| {
            let part = (value - week.0) / (week.1 - week.0).max(1.0);
            track.left + (wide * part).round() as i32
        };
        let bar = RECT {
            left: at(day.low),
            right: at(day.high) + 2 * half,
            ..track
        };
        let warm = self.warm();
        round_box(hdc, bar, half, 0, warm, warm, quiet);
    }
}
