//! Renderer seam and a dependency-free software painter.
//!
//! No UI framework is picked yet, so the pill is drawn here into a
//! premultiplied BGRA buffer (what `UpdateLayeredWindow` wants). A future
//! framework implements [`PillRenderer`] itself and can ignore [`paint`].

use design_tokens::pets::SIZE;
use design_tokens::{Rgb, TokenSet};

use crate::{EchoFrame, PetPose, PillFrame, PillState, Shape, GUEST_WIDTH};

/// Anything that can put a frame on screen.
pub trait PillRenderer {
    type Error;
    fn show(&mut self, frame: &PillFrame) -> Result<(), Self::Error>;
    fn hide(&mut self) -> Result<(), Self::Error>;
}

pub trait EchoRenderer {
    type Error;
    fn show(&mut self, frame: &EchoFrame) -> Result<(), Self::Error>;

    /// The button that was pressed since the last call, counted from 0.
    fn pressed(&mut self) -> Option<usize> {
        None
    }

    fn hide(&mut self) -> Result<(), Self::Error>;
    fn pump(&mut self) -> Result<bool, Self::Error> {
        Ok(false)
    }
}

/// Gap between the top of the work area and the pill, in DIPs.
pub const TOP_MARGIN: f32 = 8.0;
pub const ECHO_PILL_WIDTH: f32 = 320.0;
pub const ECHO_PILL_HEIGHT: f32 = 56.0;
/// The button on the right of the Echo pill: width, height, gap to the edge.
const ECHO_BUTTON: (f32, f32, f32) = (92.0, 32.0, 12.0);
const SIDE: f32 = 8.0;

/// Premultiplied BGRA, top-down rows, `width * 4` bytes per row.
#[derive(Clone, Debug)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Canvas size in physical pixels for a DPI scale (1.0 = 96 DPI).
pub fn canvas_size(scale: f32) -> (u32, u32) {
    let w = ((Shape::MAX.width + 2.0 * SIDE) * scale).ceil() as u32;
    let h = ((Shape::MAX.height + TOP_MARGIN + SIDE) * scale).ceil() as u32;
    (w, h)
}

pub fn echo_canvas_size(scale: f32) -> (u32, u32) {
    let w = ((ECHO_PILL_WIDTH + 2.0 * SIDE) * scale).ceil() as u32;
    let h = ((ECHO_PILL_HEIGHT + TOP_MARGIN + SIDE) * scale).ceil() as u32;
    (w, h)
}

/// Solid colours from design-tokens: ink surface, rose mark, paper glyphs.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub surface: Rgb,
    pub border: Rgb,
    pub glyph: Rgb,
    pub mark: Rgb,
    pub done: Rgb,
    pub error: Rgb,
    pub muted: Rgb,
    pub warning: Rgb,
    /// The edge, signs and name while a guest listens.
    pub guest: Rgb,
}

/// Words that the platform draws over a canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    /// Left, top, right, bottom in the canvas.
    pub rect: [i32; 4],
    /// Letter size in DIP.
    pub height: f32,
    pub color: Rgb,
    /// One line in the middle, or as many as it takes from the left.
    pub center: bool,
}

impl Colors {
    pub fn from_tokens() -> Colors {
        let t = TokenSet::embedded();
        let c = |r: Result<Rgb, _>| r.expect("design token present");
        Colors {
            surface: c(t.palette_color("ink")),
            border: c(t.theme_color("dark", "border")),
            glyph: c(t.palette_color("paper")),
            mark: c(t.palette_color("rose")),
            done: c(t.syntax_color("dark", "success")),
            error: c(t.syntax_color("dark", "error")),
            muted: c(t.theme_color("dark", "textMuted")),
            warning: c(t.syntax_color("dark", "warning")),
            guest: c(t.syntax_color("dark", "heading")),
        }
    }
}

/// Where the mark ends and the rest begins, from the pill's left edge.
fn content_left(frame: &PillFrame) -> f32 {
    if let Some(_) = frame.pet {
        let pet_px = frame.pet_px.clamp(1, 3) as f32;
        10.0 + pet_px * SIZE as f32 + 6.0
    } else {
        36.0
    }
}

/// The guest's name, which the platform draws over [`paint`]'s canvas. That
/// canvas must then be painted at full opacity.
pub fn pill_notice_text(frame: &PillFrame, scale: f32, colors: &Colors) -> Option<TextRun> {
    let notice = frame
        .notice
        .as_deref()
        .filter(|_| matches!(frame.state, PillState::Done | PillState::Timer))?;
    let total = canvas_size(scale).0 as f32;
    let left = total / 2.0
        + (content_left(frame) + frame.guest.map_or(0.0, |_| GUEST_WIDTH) - frame.shape.width / 2.0)
            * scale;
    let right = total / 2.0 + (frame.shape.width / 2.0 - 14.0) * scale;
    let shown = frame.content_opacity.clamp(0.0, 1.0);
    let mix = |from: u8, to: u8| (from as f32 + (to as f32 - from as f32) * shown).round() as u8;
    let (from, to) = (colors.surface, colors.glyph);
    Some(TextRun {
        text: notice.to_string(),
        rect: [
            left,
            TOP_MARGIN * scale,
            right,
            (TOP_MARGIN + frame.shape.height) * scale,
        ]
        .map(|edge| edge.round() as i32),
        height: 13.0,
        color: Rgb {
            r: mix(from.r, to.r),
            g: mix(from.g, to.g),
            b: mix(from.b, to.b),
        },
        center: true,
    })
}

/// The guest's name, or what failed, which the platform draws over [`paint`]'s
/// canvas. That canvas must then be painted at full opacity.
pub fn pill_text(frame: &PillFrame, scale: f32, colors: &Colors) -> Option<TextRun> {
    let failed = frame
        .error
        .as_deref()
        .filter(|_| frame.state == PillState::Error);
    let name = failed.or(frame.guest.filter(|_| frame.state != PillState::Hidden))?;
    // The reason takes the room right of the mark; the guest's edge still shows.
    let (room, ink) = match failed {
        Some(_) => (frame.shape.width - content_left(frame) - 12.0, colors.error),
        None => (GUEST_WIDTH - 10.0, colors.guest),
    };
    let left =
        canvas_size(scale).0 as f32 / 2.0 + (content_left(frame) - frame.shape.width / 2.0) * scale;
    let shown = frame.content_opacity.clamp(0.0, 1.0);
    let mix = |from: u8, to: u8| (from as f32 + (to as f32 - from as f32) * shown).round() as u8;
    let (from, to) = (colors.surface, ink);
    Some(TextRun {
        text: name.to_string(),
        rect: [
            left,
            TOP_MARGIN * scale,
            left + room.max(0.0) * scale,
            (TOP_MARGIN + frame.shape.height) * scale,
        ]
        .map(|edge| edge.round() as i32),
        height: 15.0,
        color: Rgb {
            r: mix(from.r, to.r),
            g: mix(from.g, to.g),
            b: mix(from.b, to.b),
        },
        center: true,
    })
}

/// Draw one frame at `scale`. Everything outside the pill stays transparent.
pub fn paint(frame: &PillFrame, scale: f32, colors: &Colors) -> Canvas {
    let (width, height) = canvas_size(scale);
    let mut c = Canvas {
        width,
        height,
        pixels: vec![0; (width * height * 4) as usize],
    };
    let s = frame.shape;
    // Quiet hours dim the whole pill, outline and contents, without changing
    // its state or layout.
    let dim = if frame.dimmed { 0.35 } else { 1.0 };
    let alpha = s.opacity.clamp(0.0, 1.0) * dim;
    if alpha <= 0.0 {
        return c;
    }
    let guest_colors = Colors {
        border: colors.guest,
        mark: colors.guest,
        glyph: colors.guest,
        ..*colors
    };
    let colors = match frame.guest {
        Some(_) => &guest_colors,
        None => colors,
    };
    let cx = width as f32 / 2.0;
    let cy = (TOP_MARGIN + s.height / 2.0) * scale;
    let (hw, hh) = (s.width * scale / 2.0, s.height * scale / 2.0);

    // Outline: 1 DIP border, 2 for a guest, then the solid surface inside it.
    c.fill(colors.border, alpha, |x, y| {
        rounded_box(x - cx, y - cy, hw, hh)
    });
    let b = if frame.guest.is_some() { 2.0 } else { 1.0 } * scale;
    c.fill(colors.surface, alpha, |x, y| {
        rounded_box(x - cx, y - cy, hw - b, hh - b)
    });

    let a = alpha * frame.content_opacity.clamp(0.0, 1.0);
    if a <= 0.0 || (frame.state == PillState::Hidden && !frame.full_access) {
        return c;
    }
    let left = cx - hw;
    let right = cx + hw;
    let u = |dip: f32| dip * scale;

    // JARVIS's presence: the person's pet, or a small rose dot that an error
    // tints.
    let pet = frame
        .pet
        .as_ref()
        .filter(|_| frame.state != PillState::Hidden);
    if let Some(pose) = pet {
        c.pet(pose, left + u(10.0), cy, scale, a, frame.pet_px.clamp(1, 3));
    } else if frame.state != PillState::Hidden {
        let mark = if frame.state == PillState::Error {
            colors.error
        } else {
            colors.mark
        };
        let (mx, r) = (left + u(20.0), u(5.0));
        c.fill(mark, a, |x, y| circle(x - mx, y - cy, r));
    }

    // Content area right of the mark.
    let (x0, x1) = (
        left + u(content_left(frame) + frame.guest.map_or(0.0, |_| GUEST_WIDTH)),
        right - u(16.0),
    );
    let mid = (x0 + x1) / 2.0;
    match frame.state {
        PillState::Listening => {
            // Five bars shaped like a soft hill; height follows the mic level.
            let profile = [0.55, 0.8, 1.0, 0.8, 0.55];
            for (i, p) in profile.iter().enumerate() {
                let bx = mid + u((i as f32 - 2.0) * 10.0);
                let half = u(3.0 + frame.level.clamp(0.0, 1.0) * p * 9.0);
                let w = u(2.0);
                c.fill(colors.glyph, a, |x, y| {
                    capsule(x, y, bx, cy - half + w, bx, cy + half - w, w)
                });
            }
        }
        PillState::Thinking => {
            for i in 0..3u8 {
                let dx = mid + u((i as f32 - 1.0) * 14.0);
                let lit = if i < frame.dots { 1.0 } else { 0.3 };
                c.fill(colors.glyph, a * lit, |x, y| circle(x - dx, y - cy, u(3.5)));
            }
        }
        PillState::Acting => {
            for i in 0..3 {
                let line_y = cy + u((i as f32 - 1.0) * 7.0);
                let half = if i == 1 { 12.0 } else { 8.0 };
                c.fill(colors.mark, a, |x, y| {
                    capsule(x, y, mid - u(half), line_y, mid + u(half), line_y, u(1.8))
                });
            }
        }
        PillState::Speaking => {
            let w = u(2.0);
            c.fill(colors.glyph, a * 0.3, |x, y| {
                capsule(x, y, x0 + w, cy, x1 - w, cy, w)
            });
            if let Some(p) = frame.progress {
                let end = x0 + w + (x1 - x0 - 2.0 * w) * p.clamp(0.0, 1.0);
                c.fill(colors.mark, a, |x, y| capsule(x, y, x0 + w, cy, end, cy, w));
            }
        }
        PillState::Done | PillState::Timer => {
            if frame.notice.is_none() {
                let w = u(1.4);
                let (p0, p1, p2) = (
                    (mid - u(6.0), cy),
                    (mid - u(2.0), cy + u(4.0)),
                    (mid + u(6.0), cy - u(5.0)),
                );
                c.fill(colors.done, a, |x, y| {
                    capsule(x, y, p0.0, p0.1, p1.0, p1.1, w)
                        .min(capsule(x, y, p1.0, p1.1, p2.0, p2.1, w))
                });
            }
        }
        PillState::Error if frame.error.is_none() => {
            let w = u(1.5);
            c.fill(colors.error, a, |x, y| {
                capsule(x, y, mid, cy - u(7.0), mid, cy + u(2.0), w).min(circle(
                    x - mid,
                    y - cy - u(7.0),
                    u(1.7),
                ))
            });
        }
        PillState::Error | PillState::Hidden => {}
    }
    if frame.full_access {
        let (mx, my, radius) = if frame.state == PillState::Hidden {
            (cx, cy, u(9.0))
        } else {
            (right - u(8.0), cy - u(11.0), u(5.0))
        };
        c.fill(colors.error, a, |x, y| circle(x - mx, y - my, radius));
        let width = if frame.state == PillState::Hidden {
            u(1.8)
        } else {
            u(1.2)
        };
        c.fill(colors.glyph, a, |x, y| {
            capsule(x, y, mx, my - radius * 0.55, mx, my + radius * 0.1, width).min(circle(
                x - mx,
                y - (my + radius * 0.55),
                width * 0.85,
            ))
        });
    }
    c
}

/// Where the Echo pill's button sits in its canvas: left, top, right, bottom.
pub fn echo_button(scale: f32) -> [i32; 4] {
    let (width, height, gap) = ECHO_BUTTON;
    let right = SIDE + ECHO_PILL_WIDTH - gap;
    let top = TOP_MARGIN + (ECHO_PILL_HEIGHT - height) / 2.0;
    [right - width, top, right, top + height].map(|edge| (edge * scale).round() as i32)
}

pub fn paint_echo(frame: &EchoFrame, scale: f32, colors: &Colors) -> Canvas {
    let (width, height) = echo_canvas_size(scale);
    let mut canvas = Canvas {
        width,
        height,
        pixels: vec![0; (width * height * 4) as usize],
    };
    let alpha = frame.opacity.clamp(0.0, 1.0);
    if !frame.show_pill || alpha <= 0.0 {
        return canvas;
    }
    let cx = width as f32 / 2.0;
    let cy = (TOP_MARGIN + ECHO_PILL_HEIGHT / 2.0) * scale;
    let hw = ECHO_PILL_WIDTH * scale / 2.0;
    let hh = ECHO_PILL_HEIGHT * scale / 2.0;
    canvas.fill(colors.border, alpha, |x, y| {
        rounded_box(x - cx, y - cy, hw, hh)
    });
    let border = scale;
    canvas.fill(colors.surface, alpha, |x, y| {
        rounded_box(x - cx, y - cy, hw - border, hh - border)
    });
    let mark_x = cx - hw + 20.0 * scale;
    canvas.fill(colors.mark, alpha, |x, y| {
        circle(x - mark_x, y - cy, 5.0 * scale)
    });
    if frame.state.button().is_some() {
        let [left, top, right, bottom] = echo_button(scale).map(|edge| edge as f32);
        let (bx, by) = ((left + right) / 2.0, (top + bottom) / 2.0);
        canvas.fill(colors.mark, alpha, |x, y| {
            rounded_box(x - bx, y - by, (right - left) / 2.0, (bottom - top) / 2.0)
        });
    }
    canvas
}

/// Rectangles that catch the mouse for a full-opacity painted canvas: every
/// pixel that stays visible at `opacity`, plus the button rectangles clipped
/// to the canvas. An empty or invisible canvas catches nothing, even when
/// button rectangles are passed. Coordinates are window pixels. Rows with the
/// same span are merged so the list stays short.
pub fn hit_rects_at(canvas: &Canvas, buttons: &[[i32; 4]], opacity: f32) -> Vec<[i32; 4]> {
    let rects = visible_rects_at(canvas, opacity);
    if rects.is_empty() {
        return rects;
    }
    let width = canvas.width as i32;
    let height = canvas.height as i32;
    let mut rects = rects;
    for &[left, top, right, bottom] in buttons {
        let rect = [
            left.max(0),
            top.max(0),
            right.min(width),
            bottom.min(height),
        ];
        if rect[0] >= rect[2] || rect[1] >= rect[3] {
            continue;
        }
        if !rects.contains(&rect) {
            rects.push(rect);
        }
    }
    rects
}

/// Hit rectangles for a full-opacity canvas at its frame opacity. A hidden
/// pill has none.
pub fn pill_hit_rects(
    show_pill: bool,
    canvas: &Canvas,
    buttons: &[[i32; 4]],
    opacity: f32,
) -> Vec<[i32; 4]> {
    if !show_pill {
        return Vec::new();
    }
    hit_rects_at(canvas, buttons, opacity)
}

/// Rectangles that catch the mouse for a full-opacity painted canvas, plus
/// the button rectangles.
pub fn hit_rects(canvas: &Canvas, buttons: &[[i32; 4]]) -> Vec<[i32; 4]> {
    hit_rects_at(canvas, buttons, 1.0)
}

/// Rectangles covering every pixel with any alpha, merged into the fewest
/// rectangles with equal horizontal span on adjacent rows.
pub fn visible_rects(canvas: &Canvas) -> Vec<[i32; 4]> {
    visible_rects_at(canvas, 1.0)
}

/// Rectangles covering every pixel that stays visible after `opacity` is
/// applied, as the overlay does before `UpdateLayeredWindow`.
pub fn visible_rects_at(canvas: &Canvas, opacity: f32) -> Vec<[i32; 4]> {
    let width = canvas.width as i32;
    let height = canvas.height as i32;
    if width <= 0 || height <= 0 || opacity <= 0.0 {
        return Vec::new();
    }
    let opacity = opacity.min(1.0);
    let width_usize = width as usize;
    let row_bytes = width_usize * 4;
    if canvas.pixels.len() < height as usize * row_bytes {
        return Vec::new();
    }
    let mut finished: Vec<[i32; 4]> = Vec::new();
    let mut active: Vec<[i32; 4]> = Vec::new();
    for y in 0..height {
        let row = &canvas.pixels[y as usize * row_bytes..(y as usize + 1) * row_bytes];
        let mut spans: Vec<(i32, i32)> = Vec::new();
        let mut x = 0;
        let visible = |x: i32| {
            let alpha = row[x as usize * 4 + 3];
            if opacity >= 1.0 {
                alpha != 0
            } else {
                (alpha as f32 * opacity).round() as u8 != 0
            }
        };
        while x < width {
            while x < width && !visible(x) {
                x += 1;
            }
            if x >= width {
                break;
            }
            let left = x;
            while x < width && visible(x) {
                x += 1;
            }
            spans.push((left, x));
        }
        let mut next: Vec<[i32; 4]> = Vec::with_capacity(spans.len());
        for (left, right) in spans {
            if let Some(index) = active
                .iter()
                .position(|rect| rect[0] == left && rect[2] == right && rect[3] == y)
            {
                let mut rect = active.remove(index);
                rect[3] = y + 1;
                next.push(rect);
            } else {
                next.push([left, y, right, y + 1]);
            }
        }
        finished.extend(active.drain(..));
        active = next;
    }
    finished.extend(active);
    finished
}

pub fn paint_echo_outline(frame: &EchoFrame, width: u32, height: u32, colors: &Colors) -> Canvas {
    let mut canvas = Canvas {
        width,
        height,
        pixels: vec![0; width as usize * height as usize * 4],
    };
    let Some(outline) = frame.outline else {
        return canvas;
    };
    let alpha = outline.opacity.clamp(0.0, 1.0);
    if alpha <= 0.0 || width == 0 || height == 0 {
        return canvas;
    }
    let thickness = outline.thickness_px.clamp(2, 3).min(width).min(height);
    canvas.fill_rect(0, 0, width, thickness, colors.mark, alpha);
    canvas.fill_rect(0, height - thickness, width, height, colors.mark, alpha);
    canvas.fill_rect(
        0,
        thickness,
        thickness,
        height - thickness,
        colors.mark,
        alpha,
    );
    canvas.fill_rect(
        width - thickness,
        thickness,
        width,
        height - thickness,
        colors.mark,
        alpha,
    );
    canvas
}

impl Canvas {
    /// The pet, centred on `cy` in a slot `pet_px * 16` DIP wide: every
    /// drawn pixel is the same whole number of real ones.
    fn pet(&mut self, pose: &PetPose, left: f32, cy: f32, scale: f32, alpha: f32, pet_px: u8) {
        // Whole physical pixels, never larger than the slot at fractional DPI.
        let px = ((pet_px as f32 * scale).floor() as u32).max(1);
        let half = (SIZE as u32 * px) as f32 / 2.0;
        let slot = pet_px as f32 * SIZE as f32 * scale;
        let room = (slot - 2.0 * half) / 2.0;
        let lift = if pose.hop {
            2.0 * scale
        } else if pose.look_up {
            1.5 * scale
        } else {
            0.0
        };
        let closed_eyes = pose.moving || pose.sleeping;
        let (x0, y0) = (
            (left + room).max(0.0).round() as u32,
            (cy - half - lift).max(0.0).round() as u32,
        );
        for y in 0..SIZE {
            for x in 0..SIZE {
                let Some(color) = pose.pet.pixel(closed_eyes, x, y) else {
                    continue;
                };
                let (x, y) = (x0 + x as u32 * px, y0 + y as u32 * px);
                self.fill_over(x, y, px, color, alpha);
            }
        }
    }

    /// A square of `size` pixels, over what is there.
    fn fill_over(&mut self, x0: u32, y0: u32, size: u32, color: Rgb, alpha: f32) {
        for y in y0..(y0 + size).min(self.height) {
            for x in x0..(x0 + size).min(self.width) {
                self.over(x, y, color, alpha);
            }
        }
    }

    fn over(&mut self, x: u32, y: u32, color: Rgb, cov: f32) {
        let i = ((y * self.width + x) * 4) as usize;
        let px = &mut self.pixels[i..i + 4];
        for (k, ch) in [color.b, color.g, color.r, 255].into_iter().enumerate() {
            px[k] = (ch as f32 * cov + px[k] as f32 * (1.0 - cov)).round() as u8;
        }
    }

    fn fill_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, color: Rgb, alpha: f32) {
        for y in y0..y1 {
            for x in x0..x1 {
                let index = ((y * self.width + x) * 4) as usize;
                self.pixels[index] = (color.b as f32 * alpha).round() as u8;
                self.pixels[index + 1] = (color.g as f32 * alpha).round() as u8;
                self.pixels[index + 2] = (color.r as f32 * alpha).round() as u8;
                self.pixels[index + 3] = (255.0 * alpha).round() as u8;
            }
        }
    }

    /// Source-over a solid colour with signed-distance coverage (anti-aliased).
    pub(crate) fn fill(&mut self, color: Rgb, alpha: f32, sdf: impl Fn(f32, f32) -> f32) {
        for y in 0..self.height {
            for x in 0..self.width {
                let d = sdf(x as f32 + 0.5, y as f32 + 0.5);
                let cov = (0.5 - d).clamp(0.0, 1.0) * alpha;
                if cov <= 0.0 {
                    continue;
                }
                self.over(x, y, color, cov);
            }
        }
    }
}

/// Stadium (fully rounded box) with half extents `hw`, `hh`.
fn rounded_box(px: f32, py: f32, hw: f32, hh: f32) -> f32 {
    rounded_rect(px, py, hw, hh, hw.min(hh))
}

/// Box with corners of radius `r`, as far as they fit.
pub(crate) fn rounded_rect(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.min(hw).min(hh).max(0.0);
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

fn circle(px: f32, py: f32, r: f32) -> f32 {
    (px * px + py * py).sqrt() - r
}

/// Line from (ax, ay) to (bx, by) with round caps, half-thickness `r`.
fn capsule(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let (pax, pay, bax, bay) = (px - ax, py - ay, bx - ax, by - ay);
    let len2 = bax * bax + bay * bay;
    let h = if len2 == 0.0 {
        0.0
    } else {
        ((pax * bax + pay * bay) / len2).clamp(0.0, 1.0)
    };
    let (dx, dy) = (pax - bax * h, pay - bay * h);
    (dx * dx + dy * dy).sqrt() - r
}
