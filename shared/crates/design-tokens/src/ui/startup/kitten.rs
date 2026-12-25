//! A cat of the person's own, in place of the drawn one: a kitten in the
//! grass under a white sky, LyfeOS in tall letters, a row of blue stars and a
//! purple one. The picture is not in Git: its letters come from a file,
//! `pictures/startup-cat.txt` beside Settings.

use super::{put, Art, Place};
use crate::ui::bloom::{hash, lerp, mix, scale, smooth, Cell, Frame};
use std::f32::consts::PI;
use std::sync::OnceLock;

struct Kitten {
    /// Seven poses of a nod, 3 looks ahead, then an ear that flicks.
    kitten: Art,
    grass: Art,
    /// One letter of LyfeOS per frame, each in its place in the word.
    word: Art,
}

static KITTEN: OnceLock<Kitten> = OnceLock::new();

const HIGH: f32 = 64.0;
const KITTEN_W: f32 = 69.0;
const GRASS_W: i32 = 208;
/// How far each letter moves right: y and f would touch.
const GAPS: [f32; 6] = [0.0, 0.0, 3.0, 4.0, 4.0, 4.0];
const WORD_W: f32 = 104.0 + GAPS[5];
const SKY: [u8; 3] = [238, 242, 248];

/// Takes the three drawings of the file, parted by a line `=`. `false`, and
/// the drawn cat stays, when they are not what this scene needs.
pub fn use_kitten(text: String) -> bool {
    let text: &'static str = text.replace('\r', "").leak();
    let arts: Vec<Art> = text.split("\n=\n").map(Art::read).collect();
    let Ok([kitten, grass, word]) = <[Art; 3]>::try_from(arts) else {
        return false;
    };
    let whole = [(&kitten, 9), (&grass, 1), (&word, 6)];
    let right = whole.iter().all(|(art, n)| art.frames.len() == *n);
    let scene = Kitten {
        kitten,
        grass,
        word,
    };
    right && KITTEN.set(scene).is_ok()
}

pub fn here() -> bool {
    KITTEN.get().is_some()
}

/// Day breaks, the letters are pulled down one by one, the stars pop up from
/// left to right. Then the kitten nods in the sun while the grass moves.
pub fn at(mut frame: Frame, t: f32) -> Frame {
    let Some(art) = KITTEN.get() else {
        return frame;
    };
    let (w, h) = (frame.w as f32, frame.h as f32);
    let k = h / HIGH;

    // Light comes up from behind the grass.
    let dawn = 2.1 * smooth(0.3, 2.2, t);
    let light = |y: f32| smooth(0.0, 1.0, dawn - 1.6 * (y / h - 0.56).abs());
    for y in 0..frame.h {
        let l = light(y as f32);
        let sky = if l < 0.5 {
            mix([0, 0, 0], [120, 160, 236], l * 2.0)
        } else {
            mix([120, 160, 236], SKY, l * 2.0 - 1.0)
        };
        for x in 0..frame.w {
            let n = y * frame.w + x;
            let ch = b".:-."[(hash(n as u32) * 3.99) as usize];
            if l > 0.01 {
                frame.cells[n] = Cell {
                    ch: ch as char,
                    rgb: mix(sky, [150, 178, 226], 0.6 * l),
                    bg: sky,
                };
            }
        }
    }
    let lit = |v: f32, top: f32| [light((v + top) * k); 3];

    // Wide screens get air at both sides, narrow ones none.
    let air = ((w - 2.0 * h) * 0.16).max(0.0);
    let kitten_x = w - KITTEN_W * k - air;

    let grass = Place {
        wrap: Some(GRASS_W),
        shade: 0.88,
        pale: 0.35,
        ..Place::new(0.0, 32.0 * k, k)
    };
    put(&mut frame, &art.grass, 0, &grass, |_, v, _| lit(v, 32.0));
    sway(&mut frame, t, k);

    let kitten = Place {
        shade: 0.9,
        pale: 0.35,
        ..Place::new(kitten_x, 0.0, k)
    };
    put(&mut frame, &art.kitten, pose(t), &kitten, |u, v, _| {
        // Its own grass melts into the rest at the sides.
        let side = (u / 7.0).min((KITTEN_W - u) / 13.0);
        let speck = hash((u as u32) << 8 | v as u32);
        if v > 34.0 && side < speck {
            [0.0; 3]
        } else {
            lit(v, 0.0)
        }
    });

    let left = air.max(3.0 * k);
    let room = kitten_x + 3.0 * k - left;
    let word = room.min(118.0 * k);
    for (n, gap) in GAPS.into_iter().enumerate() {
        let grown = pull((t - 2.5 - 0.2 * n as f32) / 0.6);
        if grown > 0.02 {
            let wide = word / WORD_W;
            let place = Place {
                tall: k * grown / wide,
                shade: 1.0,
                pale: 0.5,
                ..Place::new(left + gap * wide, 1.6 * k, wide)
            };
            put(&mut frame, &art.word, n, &place, |_, _, _| [1.0; 3]);
        }
    }

    // The stars, where they are in the picture: x, y and size in thousandths.
    const STARS: [(f32, f32, f32); 8] = [
        (151.0, 768.0, 66.0),
        (283.0, 830.0, 62.0),
        (409.0, 888.0, 58.0),
        (524.0, 914.0, 55.0),
        (630.0, 938.0, 52.0),
        (733.0, 893.0, 49.0),
        (832.0, 851.0, 47.0),
        (932.0, 808.0, 45.0),
    ];
    for (i, (x, y, size)) in STARS.into_iter().enumerate() {
        let since = t - 4.2 - 0.13 * i as f32;
        let beat = 1.0 + 0.07 * (t * 2.4 - i as f32 * 0.7).sin();
        let shape = Star {
            x: air * 0.5 + x / 1000.0 * (w - air),
            y: y / 1000.0 * h,
            size: size / 1000.0 * h * pull(since / 0.4) * beat,
            rays: 5,
            waist: 0.42,
            turn: 0.0,
        };
        shape.draw(&mut frame, [22, 26, 255], '*');
    }
    let since = t - 5.4;
    Star {
        x: w - (0.225 * h).max(air * 0.6),
        y: 0.115 * h,
        size: 0.105 * h * pull(since / 0.5),
        rays: 11,
        waist: 0.38,
        turn: 0.25 * t + 2.0 * (1.0 - smooth(0.0, 0.8, since)),
    }
    .draw(&mut frame, [190, 84, 240], '%');
    frame
}

/// Grows from 0 to 1, a little too far and back.
fn pull(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.5 * t * t * t + 1.5 * t * t
}

fn pose(t: f32) -> usize {
    let nod = |from: f32, to: f32| 3.0 * (PI * ((t - from) / (to - from)).clamp(0.0, 1.0)).sin();
    match t {
        t if (5.8..6.04).contains(&t) => [7, 8, 7][((t - 5.8) / 0.08) as usize % 3],
        t if (10.0..10.24).contains(&t) => [7, 8, 7][((t - 10.0) / 0.08) as usize % 3],
        t if t < 5.8 => (3.0 - nod(2.8, 5.4)).round() as usize,
        _ => (3.0 + nod(6.5, 9.6)).round() as usize,
    }
}

/// Wind in the tops of the grass: rows shift, more the higher they are.
fn sway(frame: &mut Frame, t: f32, k: f32) {
    let w = frame.w;
    for y in 0..frame.h {
        let high = 1.0 - (y as f32 / k - 36.0) / 26.0;
        if !(0.0..1.0).contains(&high) {
            continue;
        }
        let from = frame.cells[y * w..(y + 1) * w].to_vec();
        for x in 0..w {
            let wave = (t * 1.5 - x as f32 / k * 0.05).sin() + 0.4 * (t * 2.7 + y as f32).sin();
            let shift = (wave * high * 1.8 * k).round() as i32;
            let at = (x as i32 + shift).clamp(0, w as i32 - 1) as usize;
            frame.cells[y * w + x] = from[at];
        }
    }
}

/// A star with straight sides. Sizes are in rows; a cell is half as wide.
struct Star {
    x: f32,
    y: f32,
    size: f32,
    rays: u32,
    /// The inner corners' distance, of the rays' length.
    waist: f32,
    turn: f32,
}

impl Star {
    fn holds(&self, x: f32, y: f32) -> bool {
        let far = (x * x + y * y).sqrt() / self.size;
        let half = PI / self.rays as f32;
        let angle = (x.atan2(-y) + self.turn).rem_euclid(2.0 * half);
        let angle = angle.min(2.0 * half - angle);
        // Inside the line from the tip to the inner corner.
        let (px, py) = (far * angle.cos(), far * angle.sin());
        let (cx, cy) = (self.waist * half.cos(), self.waist * half.sin());
        (cx - 1.0) * py - cy * (px - 1.0) >= 0.0
    }

    fn draw(&self, frame: &mut Frame, colour: [u8; 3], ch: char) {
        if self.size < 0.3 {
            return;
        }
        for row in 0..frame.h {
            for col in 0..frame.w {
                let (x, y) = ((col as f32 - self.x) / 2.0, row as f32 - self.y);
                if x.abs() > self.size + 1.0 || y.abs() > self.size + 1.0 {
                    continue;
                }
                let inside = (0..16).filter(|i| {
                    let (a, b) = ((i % 4) as f32 / 8.0, (i / 4) as f32 / 4.0);
                    self.holds(x + a + 0.0625, y + b + 0.125)
                });
                let part = inside.count() as f32 / 16.0;
                if part < 0.2 {
                    continue;
                }
                // Lit from the upper left, like the rest.
                let side = lerp(1.15, 0.8, ((x + y) / self.size + 1.0) / 2.0);
                let cell = &mut frame.cells[row * frame.w + col];
                let bg = mix(cell.bg, scale(colour, side), part);
                *cell = Cell {
                    ch: if part > 0.5 { ch } else { cell.ch },
                    rgb: mix(bg, [255; 3], 0.35),
                    bg,
                };
            }
        }
    }
}
