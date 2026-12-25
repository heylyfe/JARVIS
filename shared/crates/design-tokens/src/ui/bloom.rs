//! The Bloom startup: a 3D rose drawn in ASCII. A dot grows into a bud,
//! the bud opens and turns, the petals blow away to the right while a
//! golden seed drifts after them, then "Welcome to LyfeOS" fades in and
//! slides up to become the top of the page. Original geometry and code.
//!
//! Everything is computed from the clock, so any frame can be drawn on its
//! own (tests, skip, reduced motion). 24 fps, one write per frame.

use std::f32::consts::PI;

/// Smallest canvas (a default 120x30 console fits it); larger consoles get
/// a larger, finer rose, up to `MAX`.
pub const MIN: (usize, usize) = (72, 28);
const MAX: (usize, usize) = (240, 64);
pub const FPS: u32 = 24;

/// Timeline, in seconds.
const DOT: f32 = 0.7; // a single point of light
const BUD: f32 = 2.6; // ...grows into a closed bud
const OPEN: f32 = 4.8; // ...opens
const HOLD: f32 = 6.4; // ...turns, fully open
const GONE: f32 = 8.3; // ...blown away to the right
pub(super) const DARK: f32 = 8.6; // black
const LETTER: f32 = 0.28; // big letters appear one after another...
const SHINE: f32 = 10.3; // ...a gold light runs across them
pub const STAY: f32 = 11.6; // the title rests
pub const END: f32 = 12.2; // and has slid up to the top row

/// The title: a small line, "LyfeOS" in large letters, a small line.
pub const TITLE_LINES: [&str; 3] = ["Welcome to", "LyfeOS", "Bienvenue"];
/// Rows the title takes on the page.
pub const TITLE_H: usize = 2 + BIG_H + 2;
const BIG_H: usize = 8;

/// "LyfeOS" in an original 5x8 pixel face; each pixel is two cells wide so
/// it looks square. Row 6 is the baseline, row 7 the descender.
const BIG: [[&str; BIG_H]; 6] = [
    [
        "#....", "#....", "#....", "#....", "#....", "#....", "#####", ".....",
    ],
    [
        ".....", ".....", "#...#", "#...#", "#...#", ".####", "....#", ".###.",
    ],
    [
        "..##.", ".#...", "####.", ".#...", ".#...", ".#...", ".#...", ".....",
    ],
    [
        ".....", ".....", ".###.", "#...#", "#####", "#....", ".###.", ".....",
    ],
    [
        ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.", ".....",
    ],
    [
        ".####", "#....", "#....", ".###.", "....#", "....#", "####.", ".....",
    ],
];

const PETALS: usize = 15;
const RAMP: &[u8] = b".:-=+*o%#@";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub rgb: [u8; 3],
    /// Background shade; black means the console's own background.
    pub bg: [u8; 3],
}

const EMPTY: Cell = Cell {
    ch: ' ',
    rgb: [0, 0, 0],
    bg: [0, 0, 0],
};

/// A `w` x `h` grid of cells, row by row.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub cells: Vec<Cell>,
}

impl Frame {
    pub fn new(w: usize, h: usize) -> Frame {
        Frame {
            w,
            h,
            cells: vec![EMPTY; w * h],
        }
    }

    /// The canvas for a console of `cols` x `rows`, keeping two rows free.
    pub fn fit(cols: usize, rows: usize) -> Frame {
        let w = cols.saturating_sub(1).clamp(MIN.0, MAX.0);
        let h = rows.saturating_sub(2).clamp(MIN.1, MAX.1);
        Frame::new(w, h)
    }

    fn title_row(&self) -> usize {
        (self.h - TITLE_H) / 2
    }
}

pub(super) fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Small deterministic noise in 0..1.
pub(super) fn hash(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

/// Dark wine in the folds, rose in the body, near-white pink at the edges.
fn rose_colour(l: f32) -> [u8; 3] {
    const STOPS: [(f32, [f32; 3]); 4] = [
        (0.0, [46.0, 6.0, 22.0]),
        (0.35, [150.0, 40.0, 88.0]),
        (0.7, [226.0, 110.0, 160.0]),
        (1.0, [255.0, 222.0, 236.0]),
    ];
    let l = l.clamp(0.0, 1.0);
    let i = STOPS.iter().rposition(|s| s.0 <= l).unwrap_or(0).min(2);
    let (a, b) = (STOPS[i], STOPS[i + 1]);
    let t = (l - a.0) / (b.0 - a.0);
    [0, 1, 2].map(|c| lerp(a.1[c], b.1[c], t) as u8)
}

pub(super) fn scale(rgb: [u8; 3], k: f32) -> [u8; 3] {
    rgb.map(|c| (c as f32 * k.clamp(0.0, 1.0)) as u8)
}

type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: V3) -> V3 {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-6);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// One petal as a grid of points (y up). `layer` 0 is the innermost petal,
/// 1 the outermost; `open` 0 is a closed bud, 1 a full bloom.
fn petal(k: usize, open: f32, nu: usize, nv: usize) -> (Vec<V3>, usize, usize) {
    let layer = k as f32 / (PETALS - 1) as f32;
    let theta = k as f32 * 2.399_963; // golden angle
                                      // Outer petals open first, the heart stays cupped.
    let o = smooth(0.0, 1.0, open * 1.5 - (1.0 - layer) * 0.5);
    let r0 = 0.05 + 0.15 * layer;
    let len = 0.5 + 0.45 * layer;
    let width = 2.2 + 1.6 * layer;
    let lean = 0.05 + o * (0.05 + 0.3 * layer);
    // Outer tips roll outwards as they open; the heart's tips stay tucked in.
    let curl = o * 0.9 * layer * layer - (1.0 - layer) * 0.5 * (1.0 - 0.6 * o);
    let base = -0.1 * layer;
    let cup = o * 1.6 * layer;

    // The petal's spine: lean grows towards the tip, which curls outwards.
    let mut spine = Vec::with_capacity(nv);
    let (mut r, mut y) = (r0, base);
    for j in 0..nv {
        let v = j as f32 / (nv - 1) as f32;
        spine.push((r, y));
        // Outer petals leave the base almost flat, cup upwards, then curl.
        let a = cup * (1.0 - v).powf(1.5) + lean * v.powf(0.8) + curl * smooth(0.55, 1.0, v);
        r += a.sin() * len / (nv - 1) as f32;
        y += 1.2 * a.cos() * len / (nv - 1) as f32; // a little taller than wide
    }

    let mut pts = Vec::with_capacity(nu * nv);
    for (j, &(r, y)) in spine.iter().enumerate() {
        let v = j as f32 / (nv - 1) as f32;
        let shape = (PI * (0.12 + 0.8 * v)).sin().powf(0.7);
        for i in 0..nu {
            let u = i as f32 / (nu - 1) as f32 - 0.5;
            let a = theta + u * width * shape;
            // Edges roll back a little on open petals.
            let rr = r + o * layer * 0.12 * (u * 2.0).powi(2) * v;
            pts.push([rr * a.cos(), y - 0.04 * (u * 2.0).powi(2) * v, rr * a.sin()]);
        }
    }
    (pts, nu, nv)
}

/// What a surface is made of: sets its colour and how it is shaded.
#[derive(Clone, Copy, PartialEq)]
enum Stuff {
    Petal,
    Leaf,
    Stem,
}

/// The stem: a thin, slightly bent tube hanging from the head.
fn stem(len: f32, nu: usize, nv: usize) -> Vec<V3> {
    let mut pts = Vec::with_capacity(nu * nv);
    for j in 0..nv {
        let v = j as f32 / (nv - 1) as f32;
        let (cx, cy) = (0.12 * v * v, -0.05 - v * len);
        for i in 0..nu {
            let a = i as f32 / (nu - 1) as f32 * 2.0 * PI;
            pts.push([cx + 0.025 * a.cos(), cy, 0.025 * a.sin()]);
        }
    }
    pts
}

/// A leaf leaving the stem at `at` (0 top, 1 bottom) towards `dir`.
fn leaf(stem_len: f32, at: f32, dir: f32, nu: usize, nv: usize) -> Vec<V3> {
    let (sx, sy) = (0.12 * at * at, -0.05 - at * stem_len);
    let (dx, dz) = (dir.cos(), dir.sin());
    let len = 0.55;
    let mut pts = Vec::with_capacity(nu * nv);
    for j in 0..nv {
        let v = j as f32 / (nv - 1) as f32;
        // Out and up, then the tip droops.
        let out = v * len;
        let up = (0.45 * v - 0.55 * v * v) * len;
        let half = 0.17 * (PI * v).sin().powf(0.8);
        for i in 0..nu {
            let u = i as f32 / (nu - 1) as f32 - 0.5;
            let across = 2.0 * u * half;
            // Folded a little along the midrib.
            let fold = 0.08 * (2.0 * u).abs() * half;
            pts.push([
                sx + dx * out - dz * across,
                sy + up + fold,
                dz * out + dx * across,
            ]);
        }
    }
    pts
}

/// Picks an outline character from the direction of open space around a
/// cell (`nx`, `ny` in cells, y down). Cells are about twice as tall as wide.
fn edge(nx: f32, ny: f32) -> Option<char> {
    let (x, y) = (nx, ny * 2.0);
    if x == 0.0 && y == 0.0 {
        return None;
    }
    Some(if y.abs() >= 2.2 * x.abs() {
        if y > 0.0 {
            '_'
        } else {
            '-'
        }
    } else if x.abs() >= 2.2 * y.abs() {
        if x < 0.0 {
            '('
        } else {
            ')'
        }
    } else if x * y > 0.0 {
        '/'
    } else {
        '\\'
    })
}

fn leaf_colour(l: f32) -> [u8; 3] {
    let l = l.clamp(0.0, 1.0);
    [
        lerp(18.0, 150.0, l) as u8,
        lerp(40.0, 196.0, l) as u8,
        lerp(24.0, 120.0, l) as u8,
    ]
}

/// The plant at `size` (0..1) and `open` (0..1), turned by `yaw`: the rose
/// head, a stem and two leaves, outlined and shaded.
fn rose(mut frame: Frame, size: f32, open: f32, yaw: f32) -> Frame {
    let (w, h) = (frame.w, frame.h);
    let mut depth = vec![f32::MAX; w * h];
    let mut lum = vec![0.0f32; w * h];
    let mut id = vec![0u16; w * h];
    let mut stuff = vec![Stuff::Petal; w * h];
    let (cy, sy) = (yaw.cos(), yaw.sin());
    let pitch: f32 = 0.7; // seen from above, so the spiral shows
    let (cp, sp) = (pitch.cos(), pitch.sin());
    let light = norm([-0.5, 0.8, -0.6]);
    let view = |p: V3| -> V3 {
        let (x, z) = (p[0] * cy - p[2] * sy, p[0] * sy + p[2] * cy);
        let (y, z) = (p[1] * cp + z * sp, z * cp - p[1] * sp);
        [x, y, z]
    };
    // Head above the middle, stem below it.
    let sy_ = 0.38 * h as f32 * size;
    let sx = 2.0 * sy_;
    let (ox, oy) = (w as f32 / 2.0, h as f32 / 2.0 + 0.5);
    let centre = -0.15;
    // Enough points that no cell between them is missed.
    let nu = ((w as f32 * 1.3 * size) as usize).max(8);
    let nv = ((h as f32 * 1.3 * size) as usize).max(6);

    if size < 0.12 {
        // Too small to have petals: a dot.
        let b = smooth(0.0, 0.12, size);
        frame.cells[(h / 2) * w + w / 2] = Cell {
            ch: if size < 0.05 { '.' } else { 'o' },
            rgb: rose_colour(0.6 + 0.4 * b),
            bg: [0; 3],
        };
        return frame;
    }

    // The stem grows with the bud; leaves unfold as the flower opens.
    let stem_len = 1.25 * smooth(0.12, 0.5, size);
    let leaf_open = smooth(0.0, 0.6, open);
    let mut surfaces: Vec<(Vec<V3>, usize, usize, Stuff, f32)> = Vec::new();
    for k in 0..PETALS {
        let (pts, nu, nv) = petal(k, open, nu, nv);
        surfaces.push((pts, nu, nv, Stuff::Petal, 0.0));
    }
    if stem_len > 0.05 {
        surfaces.push((stem(stem_len, 8, nv), 8, nv, Stuff::Stem, 0.0));
    }
    if leaf_open > 0.0 {
        for (at, dir) in [(0.55, 0.4), (0.8, PI + 0.6)] {
            let mut pts = leaf(stem_len, at, dir, nu / 2, nv / 2);
            // Unfold from the stem.
            let (bx, by) = (0.12 * at * at, -0.05 - at * stem_len);
            for p in &mut pts {
                p[0] = bx + (p[0] - bx) * leaf_open;
                p[1] = by + (p[1] - by) * leaf_open;
                p[2] *= leaf_open;
            }
            surfaces.push((pts, nu / 2, nv / 2, Stuff::Leaf, 0.0));
        }
    }

    for (n, (pts, nu, nv, what, _)) in surfaces.iter().enumerate() {
        let (nu, nv) = (*nu, *nv);
        for j in 0..nv {
            for i in 0..nu {
                let p = view(pts[j * nu + i]);
                let x = (ox + p[0] * sx).round();
                let y = (oy - (p[1] - centre) * sy_).round();
                // Asked this way round, a point that is not a number is outside.
                let inside = x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32;
                if !inside {
                    continue;
                }
                let at = y as usize * w + x as usize;
                if p[2] >= depth[at] {
                    continue;
                }
                depth[at] = p[2];
                id[at] = n as u16 + 1;
                stuff[at] = *what;
                let du = sub(
                    pts[j * nu + (i + 1).min(nu - 1)],
                    pts[j * nu + i.saturating_sub(1)],
                );
                let dv = sub(
                    pts[(j + 1).min(nv - 1) * nu + i],
                    pts[j.saturating_sub(1) * nu + i],
                );
                let mut nrm = view(norm(cross(du, dv)));
                if nrm[2] > 0.0 {
                    nrm = nrm.map(|c| -c); // two-sided: face the viewer
                }
                let diffuse = dot(nrm, view(light)).max(0.0);
                let v = j as f32 / (nv - 1) as f32;
                lum[at] = match what {
                    // Lips catch the light, bases sink into the heart.
                    Stuff::Petal => (0.4 + 0.5 * v.powf(1.4)) * (0.4 + 0.6 * diffuse),
                    _ => 0.2 + 0.8 * diffuse,
                };
            }
        }
    }

    // Outlines: a cell whose neighbour is open air or a farther surface is
    // an edge, drawn with a character that follows the edge's direction.
    // A cell just behind a nearer surface is shaded, so layers separate.
    let at_xy = |x: i32, y: i32| -> Option<usize> {
        (x >= 0 && y >= 0 && x < w as i32 && y < h as i32).then(|| y as usize * w + x as usize)
    };
    let step = 0.15 * size.max(0.3);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let at = y as usize * w + x as usize;
            if id[at] == 0 {
                continue;
            }
            let (mut nx, mut ny, mut behind) = (0.0f32, 0.0f32, false);
            for (dx, dy) in [
                (-1, 0),
                (1, 0),
                (0, -1),
                (0, 1),
                (-1, -1),
                (1, -1),
                (-1, 1),
                (1, 1),
            ] {
                let outside = match at_xy(x + dx, y + dy) {
                    None => true,
                    Some(o) => {
                        if id[o] != 0 && id[o] != id[at] && depth[o] < depth[at] - step {
                            behind = true;
                        }
                        id[o] == 0 || (id[o] != id[at] && depth[o] > depth[at] + step)
                    }
                };
                if outside {
                    nx += dx as f32;
                    ny += dy as f32;
                }
            }
            let l = lum[at];
            let what = stuff[at];
            let outline = edge(nx, ny).filter(|_| what != Stuff::Stem);
            let colour = |l: f32| match what {
                Stuff::Petal => rose_colour(l.powf(1.2)),
                _ => leaf_colour(l),
            };
            frame.cells[at] = if let Some(ch) = outline {
                Cell {
                    ch,
                    rgb: colour((l + 0.35).max(0.7)),
                    bg: scale(colour(l), 0.8),
                }
            } else {
                let l = if behind { l * 0.4 } else { l };
                let c = ((l * RAMP.len() as f32) as usize).min(RAMP.len() - 1);
                // A solid shade under each glyph carries the shape; the
                // glyph, a little lighter, gives it texture.
                Cell {
                    ch: if what == Stuff::Stem {
                        '|'
                    } else {
                        RAMP[c] as char
                    },
                    rgb: colour((l + 0.25).min(1.0)),
                    bg: scale(colour(l), 0.8),
                }
            };
        }
    }
    frame
}

/// The golden seed left where the heart was.
fn seed(frame: &mut Frame, cx: f32, cy: f32, glow: f32) {
    let radius = 1.6 * frame.h as f32 / MIN.1 as f32;
    for y in 0..frame.h {
        for x in 0..frame.w {
            let (dx, dy) = ((x as f32 - cx) / 2.0, y as f32 - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d > radius {
                continue;
            }
            let l = (1.0 - d / radius) * glow;
            if l <= 0.05 {
                continue;
            }
            frame.cells[y * frame.w + x] = Cell {
                ch: if l > 0.6 {
                    '@'
                } else if l > 0.3 {
                    '%'
                } else {
                    '*'
                },
                rgb: scale([255, 176, 58], 0.4 + 0.6 * l),
                bg: scale([150, 90, 20], l),
            };
        }
    }
}

/// Petals leave right to left on a wind from the left, rising a little,
/// fading and thinning as they go.
fn blow(from: &Frame, t: f32) -> Frame {
    let (w, h) = (from.w, from.h);
    let mut frame = Frame::new(w, h);
    let k = w as f32 / MIN.0 as f32; // speeds in canvas widths
    for (n, cell) in from.cells.iter().enumerate() {
        if cell.ch == ' ' {
            continue;
        }
        let (x0, y0) = ((n % w) as f32, (n / w) as f32);
        let delay = 0.75 * (1.0 - x0 / w as f32) + 0.25 * hash(n as u32);
        let a = t - delay;
        if a <= 0.0 {
            frame.cells[n] = *cell;
            continue;
        }
        let life = 1.0 - a / 0.9;
        if life <= 0.0 {
            continue;
        }
        let speed = 18.0 + 22.0 * hash(n as u32 ^ 0xA5A5);
        let x = x0 + k * (speed * a + 14.0 * a * a);
        let y = y0 + k * (hash(n as u32 ^ 0x5A5A) - 0.62) * 9.0 * a;
        let (x, y) = (x.round(), y.round());
        if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
            continue;
        }
        let at = y as usize * w + x as usize;
        frame.cells[at] = Cell {
            ch: if life > 0.6 {
                cell.ch
            } else if life > 0.3 {
                ':'
            } else {
                '.'
            },
            rgb: scale(cell.rgb, life),
            // Loose petals lose their solid shade first.
            bg: scale(cell.bg, life * life * (1.0 - a / 0.3).max(0.0)),
        };
    }
    frame
}

fn write_text(frame: &mut Frame, row: usize, text: &str, rgb: [u8; 3]) {
    let start = frame.w.saturating_sub(text.chars().count()) / 2;
    for (i, ch) in text.chars().enumerate() {
        if let Some(c) = frame.cells.get_mut(row * frame.w + start + i) {
            *c = Cell {
                ch,
                rgb,
                bg: [0; 3],
            };
        }
    }
}

/// The title's colours around its gold letters: the small lines and the
/// shadow.
pub(super) struct Tint {
    pub line: [u8; 3],
    pub sub: [u8; 3],
    pub shadow: [u8; 3],
}

pub(super) const ROSE: Tint = Tint {
    line: [255, 222, 236],
    sub: [196, 120, 156],
    shadow: [52, 12, 30],
};
const GOLD: [u8; 3] = [214, 164, 74];
pub(super) const GOLD_LIGHT: [u8; 3] = [255, 236, 186];

pub(super) fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    [0, 1, 2].map(|i| lerp(a[i] as f32, b[i] as f32, t.clamp(0.0, 1.0)) as u8)
}

/// The title at `row`, `t` seconds into the startup. The big letters fade
/// in one by one, settle into gold, and a band of light runs across them.
fn title(frame: &mut Frame, row: usize, t: f32, tint: &Tint) {
    let width = BIG.len() * 12 - 2;
    let left = frame.w.saturating_sub(width) / 2;
    let shine = (t - SHINE) / 1.0; // 0..1 while the light crosses
    for (n, letter) in BIG.iter().enumerate() {
        let start = DARK + 0.2 + n as f32 * LETTER;
        let fade = smooth(start, start + 0.6, t);
        if fade <= 0.0 {
            continue;
        }
        // A deep shadow first, one row down and one cell right.
        for (r, line) in letter.iter().enumerate() {
            for (c, px) in line.bytes().enumerate() {
                if px == b'#' {
                    let x = left + n * 12 + c * 2 + 1;
                    for dx in 0..2 {
                        if let Some(cell) = frame.cells.get_mut((row + 3 + r) * frame.w + x + dx) {
                            *cell = Cell {
                                ch: ' ',
                                rgb: [0; 3],
                                bg: scale(tint.shadow, fade),
                            };
                        }
                    }
                }
            }
        }
        for (r, line) in letter.iter().enumerate() {
            for (c, px) in line.bytes().enumerate() {
                if px != b'#' {
                    continue;
                }
                let x = left + n * 12 + c * 2;
                // A slanted band of light, left to right.
                let pos = (x as f32 + 2.0 * r as f32) / (width + 2 * BIG_H) as f32;
                let glint = (1.0 - ((pos - shine) * 7.0).abs()).max(0.0);
                // New letters arrive bright, then cool to gold.
                let warm = 1.0 - smooth(start + 0.3, start + 1.0, t);
                let face = mix(GOLD, GOLD_LIGHT, warm.max(glint));
                for dx in 0..2 {
                    if let Some(cell) = frame.cells.get_mut((row + 2 + r) * frame.w + x + dx) {
                        *cell = Cell {
                            ch: if glint > 0.5 { '@' } else { '#' },
                            rgb: scale(mix(face, [255, 255, 255], 0.35), fade),
                            bg: scale(mix(face, [0, 0, 0], 0.35), fade),
                        };
                    }
                }
            }
        }
    }
    let small = smooth(DARK + 1.4, DARK + 2.2, t);
    write_text(frame, row, TITLE_LINES[0], scale(tint.line, small));
    write_text(
        frame,
        row + 3 + BIG_H,
        TITLE_LINES[2],
        scale(tint.sub, small),
    );
}

/// The title alone, finished, as `TITLE_H` rows `w` wide: what stays on
/// the page after the startup, and all that reduced motion shows of it.
pub(super) fn title_frame(w: usize, tint: &Tint) -> Frame {
    let mut frame = Frame::new(w.max(MIN.0), TITLE_H);
    title(&mut frame, 0, END, tint);
    frame
}

/// Where the title's first row is at `t`: centred, then sliding to row 0.
fn title_row(frame: &Frame, t: f32) -> usize {
    let k = smooth(STAY, END, t);
    (frame.title_row() as f32 * (1.0 - k)).round() as usize
}

/// The picture at `t` seconds, on a blank canvas the size of `canvas`.
pub fn at(canvas: &Frame, t: f32) -> Frame {
    let blank = Frame::new(canvas.w, canvas.h);
    let yaw = 0.9 + 0.32 * t.min(HOLD);
    if t < GONE {
        let size = if t < DOT {
            lerp(0.02, 0.11, smooth(0.0, DOT, t))
        } else if t < BUD {
            lerp(0.12, 0.55, smooth(DOT, BUD, t))
        } else {
            lerp(0.55, 1.0, smooth(BUD, OPEN, t))
        };
        let open = lerp(0.0, 0.12, smooth(DOT, BUD, t)) + 0.88 * smooth(BUD, OPEN, t);
        let open_rose = rose(blank, size, open, yaw);
        if t < HOLD {
            return open_rose;
        }
        let a = t - HOLD;
        let mut frame = blow(&open_rose, a);
        // The seed shows as the petals clear, then drifts after them.
        let glow = smooth(0.3, 0.8, a) * (1.0 - smooth(1.3, GONE - HOLD, a));
        let k = frame.h as f32 / MIN.1 as f32;
        let (cx, cy) = (frame.w as f32 / 2.0, frame.h as f32 / 2.0);
        seed(
            &mut frame,
            cx + k * 6.0 * a * a,
            cy + k * (1.0 + 0.8 * a),
            glow,
        );
        return frame;
    }
    title_at(blank, t, &ROSE)
}

/// Every startup's last part, on an empty canvas: the title comes, rests and
/// slides up.
pub(super) fn title_at(mut frame: Frame, t: f32, tint: &Tint) -> Frame {
    let row = title_row(&frame, t);
    title(&mut frame, row, t, tint);
    frame
}

/// The rose fully open, for reduced motion and plain consoles.
pub fn still(canvas: &Frame) -> Frame {
    rose(Frame::new(canvas.w, canvas.h), 1.0, 1.0, 0.9 + 0.32 * HOLD)
}

/// A frame as text, trailing blanks trimmed. `ansi` adds 24-bit colour and
/// clears each line before drawing it.
pub fn render(frame: &Frame, ansi: bool) -> String {
    let mut out = String::with_capacity(frame.cells.len() * 4);
    for row in frame.cells.chunks(frame.w) {
        let end = row.iter().rposition(|c| c.ch != ' ').map_or(0, |i| i + 1);
        if ansi {
            out.push_str("\x1b[2K");
        }
        let (mut fg, mut bg) = (None, [0u8; 3]);
        for c in &row[..end] {
            if ansi && c.bg != bg {
                if c.bg == [0; 3] {
                    out.push_str("\x1b[49m");
                } else {
                    let [r, g, b] = c.bg;
                    out.push_str(&format!("\x1b[48;2;{r};{g};{b}m"));
                }
                bg = c.bg;
            }
            if ansi && c.ch != ' ' && fg != Some(c.rgb) {
                let [r, g, b] = c.rgb;
                out.push_str(&format!("\x1b[38;2;{r};{g};{b}m"));
                fg = Some(c.rgb);
            }
            out.push(c.ch);
        }
        let last = fg.or((bg != [0; 3]).then_some(bg));
        if ansi && last.is_some() {
            out.push_str("\x1b[0m");
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(f: &Frame) -> usize {
        f.cells.iter().filter(|c| c.ch != ' ').count()
    }

    #[test]
    fn dot_bud_bloom_blow_away_title() {
        let c = Frame::fit(120, 30);
        assert_eq!((c.w, c.h), (119, 28));
        assert_eq!(ink(&at(&c, 0.2)), 1, "starts as a dot");
        let (bud, open) = (ink(&at(&c, BUD)), ink(&at(&c, HOLD - 0.1)));
        assert!(bud > 20 && open > bud * 3, "{bud} {open}");
        // The open rose fills a good part of the screen.
        assert!(open > c.h * c.h / 3, "{open}");
        // Blowing away: less rose, most of it on the right.
        let mid = at(&c, HOLD + 0.8);
        let right = mid
            .cells
            .chunks(c.w)
            .flat_map(|r| &r[c.w / 2..])
            .filter(|c| c.ch != ' ')
            .count();
        assert!(ink(&mid) < open && right * 2 > ink(&mid));
        // Then nothing, then the title, which ends on the top row.
        assert!(at(&c, DARK).cells.iter().all(|c| c.rgb == [0; 3]));
        let row = |t| {
            render(&at(&c, t), false)
                .lines()
                .position(|l| l.contains("Welcome to"))
        };
        assert_eq!(row(STAY), Some((c.h - TITLE_H) / 2));
        assert_eq!(row(END), Some(0));
        // Big letters: the first ones show before the last, all by the end.
        let lit = |t| ink(&at(&c, t));
        assert!(lit(DARK + 0.6) > 0 && lit(DARK + 0.6) < lit(SHINE));
        let end = render(&title_frame(c.w, &ROSE), false);
        assert_eq!(end.lines().count(), TITLE_H);
        assert!(end.lines().nth(8).unwrap().contains("##########"), "{end}");
        assert!(end.lines().last().unwrap().contains("Bienvenue"));
    }

    #[test]
    fn canvas_follows_the_console() {
        let big = Frame::fit(240, 70);
        assert_eq!((big.w, big.h), (239, 64));
        let tiny = Frame::fit(40, 10);
        assert_eq!((tiny.w, tiny.h), MIN);
        // A bigger console gets more detail, same picture.
        assert!(ink(&still(&big)) > 3 * ink(&still(&tiny)));
    }

    #[test]
    fn plain_render_is_ascii_without_escapes() {
        let c = Frame::fit(0, 0);
        let text = render(&still(&c), false);
        assert!(text.is_ascii() && !text.contains('\x1b'));
        assert_eq!(text.lines().count(), c.h);
        assert!(text.lines().all(|l| l.len() <= c.w));
        assert!(render(&still(&c), true).contains("\x1b[38;2;"));
    }

    #[test]
    fn a_frame_is_cheap() {
        // 24 fps leaves ~41 ms a frame, even on the largest canvas.
        let c = Frame::fit(1000, 1000);
        let t = std::time::Instant::now();
        for i in 0..24 {
            let _ = render(&at(&c, HOLD + i as f32 / 24.0), true);
        }
        let per = t.elapsed() / 24;
        let limit = if cfg!(debug_assertions) { 400 } else { 41 };
        assert!(per.as_millis() < limit, "{per:?}");
    }

    /// `LYFEOS_BLOOM_DUMP=dir [LYFEOS_BLOOM_SIZE=COLSxROWS] cargo test --
    /// --ignored dump` writes every frame as `char r g b` rows, for previews.
    #[test]
    fn no_stray_letter_in_the_corner() {
        for (w, h) in [(80, 25), (110, 48), (140, 40), (240, 64)] {
            let rose = still(&Frame::new(w, h));
            assert_eq!(rose.cells[0].ch, ' ', "{w}x{h}");
        }
    }

    #[test]
    #[ignore]
    fn dump() {
        let dir = std::path::PathBuf::from(std::env::var("LYFEOS_BLOOM_DUMP").unwrap());
        let size = std::env::var("LYFEOS_BLOOM_SIZE").unwrap_or("120x30".into());
        let (cols, rows) = size.split_once('x').unwrap();
        let c = Frame::fit(cols.parse().unwrap(), rows.parse().unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("size"), format!("{} {}", c.w, c.h)).unwrap();
        let n = (END * FPS as f32).ceil() as usize + FPS as usize;
        for i in 0..=n {
            let f = at(&c, i as f32 / FPS as f32);
            let s: String = f
                .cells
                .iter()
                .map(|c| {
                    let ([r, g, b], [x, y, z]) = (c.rgb, c.bg);
                    format!("{} {r} {g} {b} {x} {y} {z}\n", c.ch as u32)
                })
                .collect();
            std::fs::write(dir.join(format!("{i:04}.txt")), s).unwrap();
        }
    }
}
