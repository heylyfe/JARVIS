//! The weather outside as a small woodblock print: flat colours, a mountain,
//! a sea of seigaiha waves, and mist in bars with round ends. Original art,
//! made from the design tokens' palette, still by design.

use crate::Sky;
use design_tokens::{Rgb, TokenSet};

/// The size everything below is drawn at, before scaling.
pub const WIDTH: f32 = 376.0;
pub const HEIGHT: f32 = 264.0;

const SEA: f32 = 182.0;
const WAVE: f32 = 26.0;
const PEAK: (f32, f32) = (236.0, 62.0);

struct Inks {
    /// From the top of the sky to the horizon.
    sky: [Rgb; 4],
    light: Rgb,
    mountain: Rgb,
    snow: Rgb,
    hill: Rgb,
    mist: Rgb,
    /// The lines of a wave, and between them.
    wave: [Rgb; 2],
    boat: Rgb,
    hull: Rgb,
    fall: Rgb,
}

fn mix(from: Rgb, to: Rgb, amount: f32) -> Rgb {
    let part = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Rgb {
        r: part(from.r, to.r),
        g: part(from.g, to.g),
        b: part(from.b, to.b),
    }
}

impl Inks {
    fn new(sky: Sky, night: bool) -> Self {
        let ink = |name: &str| {
            let tokens = TokenSet::embedded();
            tokens.palette_color(name).expect("a colour of the palette")
        };
        let (cobalt, black, paper) = (ink("cobalt"), ink("ink"), ink("paper"));
        let (blue, slate) = (ink("sky"), ink("slate"));
        let navy = mix(black, cobalt, 0.28);
        if night {
            return Self {
                sky: [0.12, 0.2, 0.28, 0.38].map(|amount| mix(black, cobalt, amount)),
                light: ink("butter"),
                mountain: mix(black, cobalt, 0.1),
                snow: ink("periwinkle"),
                hill: mix(black, slate, 0.35),
                mist: mix(navy, ink("periwinkle"), 0.35),
                wave: [mix(navy, blue, 0.45), mix(black, cobalt, 0.32)],
                boat: ink("butter"),
                hull: black,
                fall: ink("periwinkle"),
            };
        }
        let grey = mix(slate, paper, 0.5);
        let clear = matches!(sky, Sky::Clear | Sky::Partly);
        let bands = if clear {
            let low = mix(ink("peach"), paper, 0.2);
            [blue, mix(blue, paper, 0.35), mix(blue, paper, 0.7), low]
        } else {
            let dark = if sky == Sky::Thunder { 0.05 } else { 0.4 };
            [0.0, 0.15, 0.3, 0.45].map(|step| mix(slate, paper, dark + step))
        };
        Self {
            sky: bands,
            light: if clear { ink("rose") } else { ink("butter") },
            mountain: mix(cobalt, slate, if clear { 0.35 } else { 0.75 }),
            snow: paper,
            hill: match sky {
                Sky::Snow => mix(paper, blue, 0.2),
                _ => mix(ink("mint"), slate, if clear { 0.35 } else { 0.6 }),
            },
            mist: if clear { paper } else { mix(grey, paper, 0.7) },
            wave: [
                mix(paper, blue, 0.25),
                mix(cobalt, slate, if clear { 0.15 } else { 0.6 }),
            ],
            boat: paper,
            hull: black,
            fall: if sky == Sky::Snow {
                paper
            } else {
                mix(black, slate, 0.4)
            },
        }
    }
}

/// The same "random" number for the same place, every time.
fn chance(a: i32, b: i32) -> f32 {
    let mixed = (a.wrapping_mul(374_761_393)).wrapping_add(b.wrapping_mul(668_265_263));
    let mixed = (mixed ^ (mixed >> 13)).wrapping_mul(1_274_126_177);
    ((mixed ^ (mixed >> 16)) & 0xFFFF) as f32 / 65536.0
}

/// A bar of mist: left, right, middle and half its height.
type Bar = (f32, f32, f32, f32);

const FEW: &[Bar] = &[
    (24.0, 128.0, 44.0, 7.0),
    (52.0, 168.0, 57.0, 7.0),
    (300.0, 400.0, 92.0, 7.0),
    (276.0, 356.0, 105.0, 7.0),
];
const MANY: &[Bar] = &[
    (-20.0, 150.0, 22.0, 10.0),
    (40.0, 214.0, 40.0, 10.0),
    (-20.0, 112.0, 58.0, 10.0),
    (196.0, 400.0, 18.0, 10.0),
    (250.0, 350.0, 36.0, 10.0),
    (292.0, 400.0, 54.0, 10.0),
];
const FOG: &[Bar] = &[
    (-20.0, 250.0, 60.0, 9.0),
    (120.0, 400.0, 82.0, 9.0),
    (-20.0, 196.0, 104.0, 9.0),
    (60.0, 340.0, 126.0, 9.0),
    (150.0, 400.0, 148.0, 9.0),
    (-20.0, 280.0, 168.0, 9.0),
];

fn in_bars(bars: &[Bar], x: f32, y: f32) -> bool {
    bars.iter().any(|(left, right, middle, half)| {
        let nearest = x.clamp(left + half, right - half);
        (x - nearest).hypot(y - middle) < *half
    })
}

/// Inside a shape with these corners.
fn in_shape(corners: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    for (index, a) in corners.iter().enumerate() {
        let b = corners[(index + 1) % corners.len()];
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    inside
}

fn color(inks: &Inks, sky: Sky, night: bool, x: f32, y: f32) -> Rgb {
    if falls(sky, x, y) {
        return inks.fall;
    }
    let bolt = [
        (112.0, 62.0),
        (90.0, 108.0),
        (106.0, 108.0),
        (88.0, 152.0),
        (130.0, 98.0),
        (113.0, 98.0),
        (132.0, 62.0),
    ];
    if sky == Sky::Thunder && in_shape(&bolt, x, y) {
        return inks.light;
    }
    // A boat, with its sail up.
    let sail = [(83.0, 160.0), (106.0, 164.0), (103.0, 190.0), (83.0, 190.0)];
    let hull = [(72.0, 192.0), (116.0, 192.0), (108.0, 200.0), (79.0, 200.0)];
    if in_shape(&sail, x, y) {
        return inks.boat;
    }
    if in_shape(&hull, x, y) {
        return inks.hull;
    }
    if y >= SEA {
        return wave(inks, x, y);
    }
    let bars = match sky {
        Sky::Clear => &[],
        Sky::Partly => FEW,
        Sky::Fog => FOG,
        _ => MANY,
    };
    if in_bars(bars, x, y) {
        return inks.mist;
    }
    let hill = SEA - 34.0 * (1.0 - ((x - 346.0) / 136.0).powi(2));
    if y > hill {
        return inks.hill;
    }
    let slope = (x - PEAK.0).abs();
    let ridge = PEAK.1 + 118.0 * (1.0 - (-(slope - 9.0).max(0.0) / 82.0).exp());
    if y > ridge {
        let teeth = 8.0 * ((x * 0.21).sin() + (x * 0.47).cos());
        return if slope < 28.0 && y < 92.0 + teeth {
            inks.snow
        } else {
            inks.mountain
        };
    }
    let (sun_x, sun_y) = (118.0, 84.0);
    if matches!(sky, Sky::Clear | Sky::Partly) {
        let disc = (x - sun_x).hypot(y - sun_y) < 34.0;
        let bitten = night && (x - sun_x - 15.0).hypot(y - sun_y + 9.0) < 29.0;
        if disc && !bitten {
            return inks.light;
        }
        let (column, row) = ((x / 34.0).floor() as i32, (y / 30.0).floor() as i32);
        let star = (
            (column as f32 + 0.2 + 0.6 * chance(column, row)) * 34.0,
            (row as f32 + 0.2 + 0.6 * chance(row, column + 9)) * 30.0,
        );
        if night && !disc && chance(column + 5, row) > 0.5 && (x - star.0).hypot(y - star.1) < 1.3 {
            return inks.snow;
        }
    }
    let band = [46.0, 88.0, 128.0].iter().filter(|edge| y > **edge);
    inks.sky[band.count()]
}

/// Seigaiha: round scales in rows, each row in front of the one above it.
fn wave(inks: &Inks, x: f32, y: f32) -> Rgb {
    let last = ((y - SEA) / (WAVE / 2.0)).floor() as i32 + 2;
    for row in (0..=last).rev() {
        let shift = if row % 2 == 0 { 0.0 } else { WAVE };
        let center = ((x - shift) / (2.0 * WAVE)).round() * 2.0 * WAVE + shift;
        let from = (x - center).hypot(y - SEA - row as f32 * WAVE / 2.0) / WAVE;
        if from < 1.0 {
            let line = [0.93..1.0, 0.64..0.71, 0.0..0.36]
                .iter()
                .any(|ring| ring.contains(&from));
            return inks.wave[usize::from(!line)];
        }
    }
    inks.wave[1]
}

/// Rain in long slanted strokes, or snow in dots.
fn falls(sky: Sky, x: f32, y: f32) -> bool {
    match sky {
        Sky::Rain | Sky::Thunder => {
            let across = (x + y * 0.28) / 9.0;
            let stroke = across.floor() as i32;
            let along = y / 74.0 + chance(stroke, 3);
            let inside = (across.fract() - 0.5).abs() * 9.0 < 0.55;
            inside && along.fract() < 0.62 && chance(stroke, along.floor() as i32) > 0.3
        }
        Sky::Snow => {
            let (column, row) = ((x / 22.0).floor() as i32, (y / 20.0).floor() as i32);
            let size = 1.4 + 1.8 * chance(column, row + 40);
            let flake = (
                (column as f32 + 0.2 + 0.6 * chance(column, row)) * 22.0,
                (row as f32 + 0.2 + 0.6 * chance(row + 7, column)) * 20.0,
            );
            chance(column + 3, row) > 0.25 && (x - flake.0).hypot(y - flake.1) < size
        }
        _ => false,
    }
}

/// Top row first, each pixel as `0x00RRGGBB`.
pub fn paint(width: usize, height: usize, sky: Sky, night: bool) -> Vec<u32> {
    // Nine looks at every pixel give smooth edges.
    const LOOKS: [f32; 3] = [1.0 / 6.0, 0.5, 5.0 / 6.0];
    let inks = Inks::new(sky, night);
    let (across, down) = (WIDTH / width as f32, HEIGHT / height as f32);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u32; 3];
            for look_y in LOOKS {
                for look_x in LOOKS {
                    let at = ((x as f32 + look_x) * across, (y as f32 + look_y) * down);
                    let Rgb { r, g, b } = color(&inks, sky, night, at.0, at.1);
                    for (sum, part) in sum.iter_mut().zip([r, g, b]) {
                        *sum += u32::from(part);
                    }
                }
            }
            pixels.push(
                sum.into_iter()
                    .fold(0, |all, part| (all << 8) | ((part + 4) / 9)),
            );
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_weather_has_its_own_picture() {
        let kinds = [
            Sky::Clear,
            Sky::Partly,
            Sky::Cloudy,
            Sky::Fog,
            Sky::Rain,
            Sky::Snow,
            Sky::Thunder,
        ];
        let mut seen = Vec::new();
        for (sky, night) in kinds.iter().flat_map(|sky| [(*sky, false), (*sky, true)]) {
            let picture = paint(94, 60, sky, night);
            assert_eq!(picture.len(), 94 * 60);
            assert!(!seen.contains(&picture), "{sky:?} at night: {night}");
            seen.push(picture);
        }
    }
}
