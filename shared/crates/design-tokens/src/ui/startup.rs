//! The three startups: Bloom (the rose, see `bloom.rs`), Dream (a cobalt moon
//! over curling clouds) and Cat (two eyes in the dark, then the whole cat).
//! All end with the same title, at the same time. A cat of the person's own
//! can take Cat's place, see `kitten.rs`.
//!
//! The moon, the clouds and the cat are our own drawings, turned into letters
//! beforehand (`art/startup.js`, `art/README.md`). Here they are only placed,
//! lit and moved, so any frame can be drawn on its own, at any size.

use super::bloom::{self, hash, lerp, mix, scale, smooth, Cell, Frame, Tint, DARK};
use std::sync::OnceLock;

#[path = "startup/kitten.rs"]
mod kitten;
pub use kitten::use_kitten;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Startup {
    #[default]
    Bloom,
    Dream,
    Cat,
}

const COBALT: Tint = Tint {
    line: [214, 230, 252],
    sub: [110, 150, 240],
    shadow: [10, 22, 92],
};
const GINGER: Tint = Tint {
    line: [255, 236, 208],
    sub: [214, 140, 84],
    shadow: [62, 28, 10],
};

impl Startup {
    pub const ALL: [Startup; 3] = [Startup::Bloom, Startup::Dream, Startup::Cat];

    /// As Settings keeps it.
    pub fn id(self) -> &'static str {
        match self {
            Startup::Bloom => "bloom",
            Startup::Dream => "dream",
            Startup::Cat => "cat",
        }
    }

    pub fn from_id(id: &str) -> Option<Startup> {
        Startup::ALL.into_iter().find(|one| one.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Startup::Bloom => "Bloom",
            Startup::Dream => "Dream",
            Startup::Cat => "Cat",
        }
    }

    /// The picture at `t` seconds, on a blank canvas the size of `canvas`.
    pub fn at(self, canvas: &Frame, t: f32) -> Frame {
        let blank = Frame::new(canvas.w, canvas.h);
        match self {
            Startup::Bloom => bloom::at(canvas, t),
            Startup::Dream if t < DARK => dream(blank, t),
            Startup::Dream => bloom::title_at(blank, t, &COBALT),
            Startup::Cat if kitten::here() => kitten::at(blank, t),
            Startup::Cat if t < DARK => cat(blank, t),
            Startup::Cat => bloom::title_at(blank, t, &GINGER),
        }
    }

    /// Does its still fill the screen, with a sky of its own?
    pub fn fills_the_screen(self) -> bool {
        self == Startup::Cat && kitten::here()
    }

    /// Its finest moment, for reduced motion, plain consoles and wallpapers.
    pub fn still(self, canvas: &Frame) -> Frame {
        match self {
            Startup::Bloom => bloom::still(canvas),
            Startup::Dream => self.at(canvas, FULL_SKY),
            Startup::Cat if kitten::here() => self.at(canvas, bloom::STAY),
            Startup::Cat => self.at(canvas, FULL_CAT),
        }
    }

    /// The finished title alone, see `bloom::TITLE_H`.
    pub fn title_frame(self, w: usize) -> Frame {
        let tint = match self {
            Startup::Bloom => &bloom::ROSE,
            Startup::Dream => &COBALT,
            Startup::Cat => &GINGER,
        };
        bloom::title_frame(w, tint)
    }
}

// ------------------------------------------------------- drawings as letters

/// Set in `art/startup-build.js`: colours start at '0', and those from `EYES`
/// on are the cat's eyes.
const FIRST: u8 = b'0';
const EYES: u8 = 60;

/// One drawing: its colours and, per frame, rows of letters and of colours.
struct Art {
    colours: Vec<[u8; 3]>,
    frames: Vec<Vec<(&'static [u8], &'static [u8])>>,
}

impl Art {
    fn read(text: &'static str) -> Art {
        // Split on the `~` line itself, not on "~\n": a Windows checkout has
        // CRLF line endings and the drawings are embedded at compile time.
        let mut parts = text.split('~');
        let hex = |c: &str| {
            let c = u32::from_str_radix(c, 16).unwrap_or(0);
            [(c >> 16) as u8, (c >> 8) as u8, c as u8]
        };
        let colours = parts.next().unwrap_or("").split_whitespace();
        Art {
            colours: colours.map(hex).collect(),
            frames: parts
                .map(|part| {
                    // The `~` line ends with LF or CRLF; blank picture rows below
                    // it must stay part of the frame.
                    let part = part
                        .strip_prefix("\r\n")
                        .or_else(|| part.strip_prefix('\n'))
                        .unwrap_or(part);
                    let lines: Vec<&[u8]> = part.lines().map(str::as_bytes).collect();
                    let (ink, tint) = lines.split_at(lines.len() / 2);
                    ink.iter().copied().zip(tint.iter().copied()).collect()
                })
                .collect(),
        }
    }

    /// The letter and colour number at a place, unless nothing is drawn there.
    fn get(&self, n: usize, x: i32, y: i32) -> Option<(u8, u8)> {
        let (ink, tint) = self.frames[n].get(usize::try_from(y).ok()?)?;
        let x = usize::try_from(x).ok()?;
        let ink = *ink.get(x).filter(|c| **c != b' ')?;
        Some((ink, tint.get(x)?.wrapping_sub(FIRST)))
    }
}

macro_rules! art {
    ($name:ident, $file:literal) => {
        fn $name() -> &'static Art {
            static ART: OnceLock<Art> = OnceLock::new();
            ART.get_or_init(|| Art::read(include_str!(concat!("../../art/startup-", $file))))
        }
    };
}
art!(cat_art, "cat.txt");
art!(moon_art, "moon.txt");
art!(cloud_art, "clouds.txt");

/// Where a drawing goes: its top left corner, `k` cells of the canvas to each
/// of its own, and, for clouds, the width after which it starts again.
struct Place {
    x: f32,
    y: f32,
    k: f32,
    /// How much taller than wide.
    tall: f32,
    wrap: Option<i32>,
    /// How bright a cell is behind its letter.
    shade: f32,
    /// How much paler the letter itself is.
    pale: f32,
}

impl Place {
    fn new(x: f32, y: f32, k: f32) -> Place {
        Place {
            x,
            y,
            k,
            tall: 1.0,
            wrap: None,
            shade: 0.78,
            pale: 0.22,
        }
    }
}

/// Puts frame `n` on the canvas. `light` gives each place of the drawing
/// (column, row, is it an eye) its light, as red, green and blue: 0 leaves the
/// canvas as it is.
fn put(
    frame: &mut Frame,
    art: &Art,
    n: usize,
    place: &Place,
    light: impl Fn(f32, f32, bool) -> [f32; 3],
) {
    // Smaller than drawn: a cell takes the mean colour of all it covers.
    let reach = |k: f32| ((1.0 / k - 1.0) / 2.0).round().max(0.0) as i32;
    let (kx, ky) = (place.k, place.k * place.tall);
    let (wide, high) = (reach(kx), reach(ky));
    for y in 0..frame.h {
        let v = (y as f32 + 0.5 - place.y) / ky;
        for x in 0..frame.w {
            let u = (x as f32 + 0.5 - place.x) / kx;
            let u = place.wrap.map_or(u, |wide| u.rem_euclid(wide as f32));
            let (col, row) = (u.floor() as i32, v.floor() as i32);
            let Some((ink, number)) = art.get(n, col, row) else {
                continue;
            };
            let eye = number >= EYES;
            let k = light(u, v, eye);
            if k.iter().all(|k| *k <= 0.02) {
                continue;
            }
            let (mut sum, mut count) = ([0u32; 3], 0);
            for dy in -high..=high {
                for dx in -wide..=wide {
                    let col = place.wrap.map_or(col + dx, |w| (col + dx).rem_euclid(w));
                    let near = art.get(n, col, row + dy).map(|(_, number)| number);
                    let Some(c) = near
                        .filter(|number| (*number >= EYES) == eye)
                        .and_then(|number| art.colours.get(usize::from(number)))
                    else {
                        continue;
                    };
                    (0..3).for_each(|i| sum[i] += u32::from(c[i]));
                    count += 1;
                }
            }
            let colour = sum.map(|c| (c / count.max(1)) as u8);
            frame.cells[y * frame.w + x] = Cell {
                ch: ink as char,
                rgb: tinted(mix(colour, [255; 3], place.pale), k),
                // Never pure black: that would let the console through.
                bg: scale(tinted(colour, k), place.shade).map(|c| c.max(1)),
            };
        }
    }
}

fn tinted(rgb: [u8; 3], k: [f32; 3]) -> [u8; 3] {
    [0, 1, 2].map(|i| (f32::from(rgb[i]) * k[i].clamp(0.0, 1.0)) as u8)
}

fn dot(frame: &mut Frame, x: f32, y: f32, ch: char, rgb: [u8; 3]) {
    let (x, y) = (x.round(), y.round());
    if x >= 0.0 && y >= 0.0 && x < frame.w as f32 && y < frame.h as f32 {
        let cell = &mut frame.cells[y as usize * frame.w + x as usize];
        (cell.ch, cell.rgb) = (ch, rgb);
    }
}

/// The letter for a flat line that crosses a cell at height `y`.
fn line(y: f32) -> char {
    ['\'', '-', '_'][((y.fract() * 3.0) as usize).min(2)]
}

// --------------------------------------------------------------------- Dream

/// One golden star wakes in the middle and climbs. The sky fills with stars,
/// the moon waxes, clouds roll in, a star falls. Then the moon turns to
/// stardust and the golden star comes back down, where the title begins.
const FULL_SKY: f32 = 6.3;
const DUST: f32 = 6.6;

fn dream(mut frame: Frame, t: f32) -> Frame {
    let (w, h) = (frame.w as f32, frame.h as f32);
    let leave = smooth(DUST, DARK - 0.5, t);

    for i in 0..(frame.w * frame.h / 34) as u32 {
        let [x, y, size, start] = [1, 2, 3, 4].map(|n| hash(i * 4 + n));
        let on = smooth(0.0, 0.5, t - 0.5 - 2.4 * start) * (1.0 - smooth(0.6, 1.0, leave));
        if on <= 0.05 {
            continue;
        }
        let twinkle = 0.72 + 0.28 * (t * (1.2 + 2.0 * size) + start * 40.0).sin();
        let tone = mix([88, 128, 246], [245, 245, 242], size * size);
        let (x, y) = (x * w, y * h);
        let ch = match size {
            s if s > 0.88 => '*',
            s if s > 0.6 => '+',
            _ => '.',
        };
        dot(&mut frame, x, y, ch, scale(tone, on * twinkle));
        if size > 0.965 {
            // The brightest have four rays.
            for (dx, dy, ray) in [
                (-1.0, 0.0, '-'),
                (1.0, 0.0, '-'),
                (0.0, -1.0, '|'),
                (0.0, 1.0, '|'),
            ] {
                dot(
                    &mut frame,
                    x + dx,
                    y + dy,
                    ray,
                    scale(tone, on * twinkle * 0.6),
                );
            }
        }
    }

    // The falling star, high on the left.
    let fall = (t - 5.2) / 0.7;
    if (0.0..1.3).contains(&fall) {
        for i in 0..40 {
            let along = fall - i as f32 * 0.008;
            if (0.0..1.0).contains(&along) {
                let (x, y) = (w * (0.06 + 0.24 * along), h * (0.08 + 0.32 * along));
                let k = (1.0 - i as f32 / 40.0) * (1.0 - along * 0.5);
                let ch = if i == 0 { '*' } else { line(y + 0.5) };
                dot(&mut frame, x, y, ch, scale([245, 245, 242], k));
            }
        }
    }

    // The moon: 62.5 rows across in its drawing, 64 rows high.
    let k = 0.7 * h / 62.5;
    let moon = Place::new(w / 2.0 - 64.0 * k, 0.42 * h - 32.0 * k, k);
    let come = smooth(1.0, 2.0, t);
    // The sun goes from behind the moon to its side.
    let sun = lerp(2.95, 1.72, smooth(1.2, 4.6, t)) - 0.05 * (t - 4.6).max(0.0);
    let (sx, sz) = (sun.sin(), sun.cos());
    let dust = leave > 0.0 && leave < 1.0;
    let lit = |u: f32, v: f32, _: bool| {
        let (x, y) = ((u - 64.0) / 62.5, (v - 32.0) / 31.25);
        let z = (1.0 - x * x - y * y).max(0.0).sqrt();
        let day = smooth(-0.06, 0.4, (x * 0.94 + y * 0.34) * sx + z * sz);
        // The night side is blue, not grey.
        [0.05, 0.11, 0.34].map(|night| come * lerp(night, 1.1, day))
    };
    let before = dust.then(|| frame.clone());
    if leave < 1.0 {
        put(&mut frame, moon_art(), 0, &moon, lit);
    }
    if let Some(sky) = before {
        frame = stardust(sky, &frame, t - DUST);
    }

    // Clouds rise from below and drift, the near ones faster.
    for (n, high, start, drift) in [(0, 0.40, 2.4, 1.6), (1, 0.31, 2.9, -3.2)] {
        let up = smooth(start, start + 1.7, t) * (1.0 - smooth(DUST + 0.3, DARK - 0.3, t));
        if up > 0.0 {
            let k = 0.4 * h / 24.0;
            let place = Place {
                wrap: Some(208),
                ..Place::new(w / 2.0 + drift * t * k, h - high * h * up, k)
            };
            put(&mut frame, cloud_art(), n, &place, |_, _, _| {
                [up * up, up * up, up]
            });
        }
    }

    // The golden star, from the middle to the upper right and back.
    let away = smooth(0.8, 2.2, t) * (1.0 - smooth(7.2, 8.3, t));
    let (x, y) = (w * (0.5 + 0.27 * away), h * (0.5 - 0.32 * away));
    let glow = smooth(0.0, 0.4, t) * (1.0 - smooth(8.35, DARK, t));
    let gold = scale(bloom::GOLD_LIGHT, glow);
    dot(&mut frame, x, y, if t < 0.3 { '.' } else { '*' }, gold);
    if away > 0.0 {
        for (dx, dy, ray) in [
            (-1.0, 0.0, '-'),
            (1.0, 0.0, '-'),
            (0.0, -1.0, '|'),
            (0.0, 1.0, '|'),
            (-2.0, 0.0, '-'),
            (2.0, 0.0, '-'),
        ] {
            dot(
                &mut frame,
                x.round() + dx,
                y.round() + dy,
                ray,
                scale(gold, 0.7),
            );
        }
    }
    frame
}

/// Everything in `full` that is not yet in `sky` lets go, cell by cell, and
/// rises as a spark that goes out.
fn stardust(sky: Frame, full: &Frame, t: f32) -> Frame {
    let mut frame = sky;
    for (n, cell) in full.cells.iter().enumerate() {
        if cell.bg == [0; 3] {
            continue;
        }
        let a = t - 0.75 * hash(n as u32);
        if a <= 0.0 {
            frame.cells[n] = *cell;
            continue;
        }
        let life = 1.0 - a / 0.7;
        if life <= 0.0 {
            continue;
        }
        let (x, y) = ((n % full.w) as f32, (n / full.w) as f32);
        let sway = (hash(n as u32 ^ 0xA5A5) - 0.5) * 0.3 * full.h as f32;
        let ch = if life > 0.6 {
            '*'
        } else if life > 0.3 {
            '+'
        } else {
            '.'
        };
        let y = y - 0.35 * full.h as f32 * a * a;
        // Sparks from the dark side are as bright as the others.
        dot(
            &mut frame,
            x + sway * a,
            y,
            ch,
            scale(mix(cell.rgb, [166, 201, 245], 0.5), life),
        );
    }
    frame
}

// ----------------------------------------------------------------------- Cat

/// When the cat looks at you, in full light.
const FULL_CAT: f32 = 3.5;
/// The frames of the drawing (`ART.cat` in `art/startup.js`).
const AHEAD: usize = 5;
const EAR: [usize; 3] = [11, 12, 11];
const WIDE: usize = 13;
const SHUT: usize = 17;

/// Which frame shows at `t`: eyes open in the dark, a blink, a look to each
/// side with one flick of an ear, a slow blink, and asleep again.
fn pose(t: f32) -> usize {
    // From `from` at `a` to `to` at `b`.
    let go = |from: usize, to: usize, a: f32, b: f32| {
        lerp(from as f32, to as f32, smooth(a, b, t)).round() as usize
    };
    match t {
        t if t < 1.2 => go(SHUT, WIDE, 0.5, 1.1),
        t if t < 1.75 => go(WIDE, SHUT, 1.6, 1.75),
        t if t < 1.95 => go(SHUT, WIDE, 1.75, 1.95),
        t if t < 2.7 => WIDE,
        t if t < 4.3 => go(AHEAD, 0, 3.6, 4.2),
        t if t < 4.54 => EAR[((t - 4.3) / 0.08) as usize % 3],
        t if t < 5.7 => go(0, 10, 4.7, 5.5),
        t if t < 6.6 => go(10, AHEAD, 5.8, 6.4),
        t if t < 6.95 => go(WIDE + 1, SHUT, 6.6, 6.9),
        t if t < 7.4 => go(SHUT, WIDE, 7.1, 7.4),
        _ => go(WIDE, SHUT, 8.0, 8.4),
    }
}

fn cat(mut frame: Frame, t: f32) -> Frame {
    let n = pose(t);
    let k = frame.h as f32 / 64.0;
    let place = Place::new(frame.w as f32 / 2.0 - 64.0 * k, 0.0, k);
    // A warm light comes from the left, and goes the way it came.
    let day = lerp(-0.6, 1.1, smooth(1.9, 3.3, t)) - 1.7 * smooth(7.3, 8.1, t);
    let lamp = |u: f32| smooth(0.0, 0.6, day + 0.55 - 0.9 * u / 128.0);
    let asleep = 1.0 - smooth(8.35, DARK, t);
    put(&mut frame, cat_art(), n, &place, |u, _, eye| {
        [if eye {
            lamp(u).max(0.85) * asleep
        } else {
            lamp(u)
        }; 3]
    });
    whiskers(&mut frame, &place, n, lamp);
    frame
}

/// Fine lines do not survive as blocks, so they are drawn as `_`, `-` and `'`.
fn whiskers(frame: &mut Frame, place: &Place, n: usize, lamp: impl Fn(f32) -> f32) {
    // The same turn of the head as in the drawing.
    let yaw = match n {
        0..=10 => (n as f32 - 5.0) * 0.06,
        11 | 12 => -0.3,
        _ => 0.0,
    };
    let every = if frame.h < 40 { 2 } else { 1 };
    for side in [-1.0f32, 1.0] {
        for i in (0..5).step_by(every) {
            let i = i as f32;
            let (x0, y0) = (
                96.0 * side * yaw.cos() + 280.0 * yaw.sin(),
                632.0 + 15.0 * i,
            );
            let (far, end) = (415.0 + 26.0 * (i % 2.0), -78.0 + 52.0 * i);
            let mut last = usize::MAX;
            for step in 0..=300 {
                let q = step as f32 / 300.0;
                let bend = 2.0 * q * (1.0 - q);
                let x = x0 + side * far * (bend * 0.5 + q * q);
                let y = y0 + bend * (end * 0.35 - 34.0) + q * q * end;
                let u = (x + 512.0) / 8.0;
                let (cx, cy) = (place.x + u * place.k, place.y + y / 16.0 * place.k);
                if cx < 0.0 || cy < 0.0 || cx as usize >= frame.w || cy as usize >= frame.h {
                    continue;
                }
                if cx as usize == last {
                    continue;
                }
                last = cx as usize;
                let light = lamp(u.clamp(0.0, 128.0)) * lerp(1.0, 0.55, q);
                if light > 0.05 {
                    let ch = line(cy);
                    let cell = &mut frame.cells[cy as usize * frame.w + cx as usize];
                    (cell.ch, cell.rgb) = (ch, scale([255, 246, 232], light));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(f: &Frame) -> usize {
        f.cells.iter().filter(|c| c.ch != ' ').count()
    }

    #[test]
    fn drawings_read_crlf_line_endings() {
        let art = Art::read("06080f~\r\nAB\r\nab\r\n~\r\nCD\r\ncd\r\n");
        assert_eq!(art.colours, vec![[0x06, 0x08, 0x0f]]);
        assert_eq!(art.frames.len(), 2);
        assert_eq!(art.frames[0], vec![(&b"AB"[..], &b"ab"[..])]);
        assert_eq!(art.frames[1], vec![(&b"CD"[..], &b"cd"[..])]);
    }

    #[test]
    fn the_drawings_are_whole() {
        for (art, frames, w, h) in [
            (cat_art(), 18, 128, 64),
            (moon_art(), 1, 128, 64),
            (cloud_art(), 2, 208, 24),
        ] {
            assert_eq!(art.frames.len(), frames);
            for frame in &art.frames {
                assert_eq!(frame.len(), h);
                for (ink, tint) in frame {
                    assert!(ink.len() <= w && ink.len() == tint.len());
                    assert!(ink.is_ascii());
                    for (a, b) in ink.iter().zip(*tint) {
                        assert_eq!(*a == b' ', *b == b' ');
                        assert!(*b == b' ' || usize::from(b - FIRST) < art.colours.len());
                    }
                }
            }
        }
    }

    #[test]
    fn each_starts_small_fills_the_screen_and_ends_on_the_title() {
        for (w, h) in [(72, 28), (119, 28), (239, 64), (270, 72)] {
            let c = Frame::new(w, h);
            for one in Startup::ALL {
                assert_eq!(Startup::from_id(one.id()), Some(one));
                assert!(ink(&one.at(&c, 0.2)) <= 1, "{one:?} starts dark");
                let full = ink(&one.still(&c));
                assert!(full > h * h / 3, "{one:?} {w}x{h}: {full}");
                let dark = one.at(&c, DARK);
                assert!(dark.cells.iter().all(|c| c.rgb == [0; 3]), "{one:?}");
                let end = bloom::render(&one.at(&c, bloom::END), false);
                assert!(end.starts_with(&" ".repeat((w - 10) / 2)) && end.contains("Welcome to"));
                assert!(bloom::render(&one.still(&c), false).is_ascii());
            }
        }
    }

    #[test]
    fn in_the_dark_only_the_eyes_shine() {
        let c = Frame::fit(120, 30);
        let green = |f: &Frame| {
            let seen = f.cells.iter().filter(|c| c.ch != ' ' && c.rgb != [0; 3]);
            seen.clone().count() > 10 && seen.clone().all(|c| c.rgb[1] >= c.rgb[0])
        };
        assert!(green(&Startup::Cat.at(&c, 1.4)));
        assert!(!green(&Startup::Cat.still(&c)));
        // Blinking and turning never ask for a frame that is not there.
        for i in 0..=(DARK * 60.0) as usize {
            assert!(pose(i as f32 / 60.0) < cat_art().frames.len());
        }
        assert_eq!((pose(1.4), pose(1.75), pose(7.0)), (WIDE, SHUT, SHUT));
    }

    #[test]
    fn a_frame_is_cheap() {
        // 24 fps leaves about 41 ms a frame, even on the largest canvas.
        let c = Frame::fit(1000, 1000);
        for one in [Startup::Dream, Startup::Cat] {
            let start = std::time::Instant::now();
            for i in 0..24 {
                let _ = bloom::render(&one.at(&c, 3.0 + i as f32 / 6.0), true);
            }
            let per = start.elapsed() / 24;
            let limit = if cfg!(debug_assertions) { 400 } else { 41 };
            assert!(per.as_millis() < limit, "{one:?} {per:?}");
        }
    }

    /// `LYFEOS_STARTUP_DUMP=dir [LYFEOS_BLOOM_SIZE=COLSxROWS]
    /// [LYFEOS_KITTEN=startup-cat.txt] cargo test --
    /// --ignored dump_startups` writes every frame as bytes, 7 to a cell
    /// (letter, colour, shade), for previews.
    #[test]
    #[ignore]
    fn dump_startups() {
        if let Ok(file) = std::env::var("LYFEOS_KITTEN") {
            assert!(use_kitten(std::fs::read_to_string(file).unwrap()));
        }
        let dir = std::path::PathBuf::from(std::env::var("LYFEOS_STARTUP_DUMP").unwrap());
        let size = std::env::var("LYFEOS_BLOOM_SIZE").unwrap_or("120x30".into());
        let (cols, rows) = size.split_once('x').unwrap();
        let c = Frame::fit(cols.parse().unwrap(), rows.parse().unwrap());
        for one in Startup::ALL {
            let mut out = Vec::new();
            for i in 0..(bloom::END * bloom::FPS as f32) as usize {
                for cell in one.at(&c, i as f32 / bloom::FPS as f32).cells {
                    out.push(cell.ch as u8);
                    out.extend(cell.rgb);
                    out.extend(cell.bg);
                }
            }
            let name = format!("{}-{}x{}.cells", one.id(), c.w, c.h);
            std::fs::write(dir.join(name), out).unwrap();
        }
    }
}
