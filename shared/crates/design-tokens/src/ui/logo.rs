//! Draws the app logos in `art/logos/*.svg` at any size, without an SVG
//! library. Only the subset those files use is understood: one tag per line,
//! `path` (absolute M L H V C Q Z), `rect`, `circle`, round strokes, and `g`
//! with a class or a clip. See `art/logos/README.md`.

use super::IconKind;

/// Class `d` is fine detail for logos above this size, class `s` replaces it below.
const SMALL: u32 = 24;
/// Rows sampled per pixel; along the row the coverage is exact.
const ROWS: usize = 8;
const CURVE_STEPS: usize = 12;

type Point = (f32, f32);
type Shape = Vec<Vec<Point>>;

impl IconKind {
    /// The logo as `size` × `size` straight-alpha BGRA, top row first.
    pub fn bgra(self, size: u32) -> Vec<u8> {
        draw(self.svg(), size)
    }

    /// The logo as `size` × `size` straight-alpha RGBA, top row first.
    pub fn rgba(self, size: u32) -> Vec<u8> {
        let mut pixels = self.bgra(size);
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        pixels
    }

    /// The logo as the bytes of a Windows `.ico` file.
    // shortcut: 128 px is the largest size, since plain bitmaps get big; add
    // a 256 px PNG entry if Explorer's extra large view looks soft.
    pub fn ico(self) -> Vec<u8> {
        const SIZES: [u32; 6] = [16, 24, 32, 48, 64, 128];
        let mut head = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
        let mut body = Vec::new();
        for size in SIZES {
            let mask = vec![0; (size.div_ceil(32) * 4 * size) as usize];
            let bytes = 40 + size * size * 4 + mask.len() as u32;
            let start = (6 + SIZES.len() * 16 + body.len()) as u32;
            head.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
            head.extend(bytes.to_le_bytes());
            head.extend(start.to_le_bytes());
            // BITMAPINFOHEADER; the height counts the picture and the mask.
            for value in [40, size, size * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
                body.extend(value.to_le_bytes());
            }
            for row in self.bgra(size).chunks_exact(size as usize * 4).rev() {
                body.extend(row);
            }
            body.extend(mask);
        }
        head.extend(body);
        head
    }
}

/// An SVG of that subset as `size` × `size` straight-alpha BGRA.
pub fn draw(svg: &str, size: u32) -> Vec<u8> {
    let scale = size as f32 / 128.0;
    let hidden = if size > SMALL { "s" } else { "d" };
    let mut canvas = vec![[0.0_f32; 4]; (size * size) as usize];
    let mut clip: Option<Vec<f32>> = None;
    // What each open `g` was: hidden, clipped or plain.
    let mut groups: Vec<(bool, bool)> = Vec::new();
    let mut in_clip = false;
    for tag in svg.lines() {
        if tag.starts_with("<clipPath") {
            in_clip = true;
        } else if tag == "</clipPath>" {
            in_clip = false;
        } else if tag.starts_with("<g") {
            groups.push((
                attribute(tag, "class") == Some(hidden),
                attribute(tag, "clip-path").is_some(),
            ));
        } else if tag == "</g>" {
            if groups.pop().is_some_and(|(_, clipped)| clipped) {
                clip = None;
            }
        } else if let Some(shape) = shape(tag) {
            if groups.iter().any(|(hidden, _)| *hidden) {
                continue;
            }
            let cover = coverage(&shape, size as usize, scale);
            if in_clip {
                clip = Some(cover);
                continue;
            }
            let color = attribute(tag, "fill")
                .filter(|fill| *fill != "none")
                .or_else(|| attribute(tag, "stroke"))
                .map_or([0.0; 3], bgr);
            for (index, pixel) in canvas.iter_mut().enumerate() {
                let alpha = cover[index] * clip.as_ref().map_or(1.0, |clip| clip[index]);
                for (channel, value) in color.into_iter().enumerate() {
                    pixel[channel] = value * alpha + pixel[channel] * (1.0 - alpha);
                }
                pixel[3] = alpha + pixel[3] * (1.0 - alpha);
            }
        }
    }
    canvas
        .into_iter()
        .flat_map(|[b, g, r, a]| {
            let byte = |value: f32| (value / a.max(1e-6) * 255.0).round().min(255.0) as u8;
            [byte(b), byte(g), byte(r), (a * 255.0).round() as u8]
        })
        .collect()
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[start..].split('"').next()
}

fn number(tag: &str, name: &str) -> f32 {
    attribute(tag, name)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0)
}

fn bgr(hex: &str) -> [f32; 3] {
    let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    [value, value >> 8, value >> 16].map(|channel| (channel & 0xFF) as f32 / 255.0)
}

fn shape(tag: &str) -> Option<Shape> {
    let mut shape = if tag.starts_with("<path") {
        path(attribute(tag, "d")?)
    } else if tag.starts_with("<circle") {
        vec![circle(
            (number(tag, "cx"), number(tag, "cy")),
            number(tag, "r"),
        )]
    } else if tag.starts_with("<rect") {
        let (x, y) = (number(tag, "x"), number(tag, "y"));
        let (w, h) = (number(tag, "width"), number(tag, "height"));
        let r = number(tag, "rx").min(w / 2.0).min(h / 2.0);
        // The four corners of a round box are the quarters of one circle.
        let quarter = circle((0.0, 0.0), r).len() / 4;
        vec![circle((0.0, 0.0), r)
            .into_iter()
            .enumerate()
            .flat_map(|(index, (cx, cy))| {
                let place = |corner: usize| {
                    let right = matches!(corner % 4, 0 | 3);
                    let low = matches!(corner % 4, 0 | 1);
                    (
                        cx + if right { x + w - r } else { x + r },
                        cy + if low { y + h - r } else { y + r },
                    )
                };
                let corner = index / quarter;
                if index % quarter == 0 {
                    vec![place(corner + 3), place(corner)]
                } else {
                    vec![place(corner)]
                }
            })
            .collect()]
    } else {
        return None;
    };
    let radius = number(tag, "stroke-width") / 2.0;
    if radius > 0.0 {
        let filled = attribute(tag, "fill") != Some("none");
        let mut pens = Vec::new();
        for line in &shape {
            let last = line.len() - usize::from(!filled);
            for index in 0..last {
                pens.push(pen(line[index], line[(index + 1) % line.len()], radius));
            }
        }
        if !filled {
            shape.clear();
        }
        // Same turning direction as the pens, so overlaps add up.
        for line in &mut shape {
            if area(line) < 0.0 {
                line.reverse();
            }
        }
        shape.extend(pens);
    }
    Some(shape)
}

fn area(line: &[Point]) -> f32 {
    (0..line.len())
        .map(|index| {
            let (a, b) = (line[index], line[(index + 1) % line.len()]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum()
}

fn arc(center: Point, radius: f32, from: f32, steps: usize, step: f32) -> Vec<Point> {
    (0..steps)
        .map(|index| {
            let angle = from + step * index as f32;
            (
                center.0 + radius * angle.cos(),
                center.1 + radius * angle.sin(),
            )
        })
        .collect()
}

fn circle(center: Point, radius: f32) -> Vec<Point> {
    arc(center, radius, 0.0, 64, std::f32::consts::TAU / 64.0)
}

/// A line drawn with a round pen.
fn pen(a: Point, b: Point, radius: f32) -> Vec<Point> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let along = (b.1 - a.1).atan2(b.0 - a.0);
    let mut line = arc(b, radius, along - FRAC_PI_2, 17, PI / 16.0);
    line.extend(arc(a, radius, along + FRAC_PI_2, 17, PI / 16.0));
    line
}

fn path(data: &str) -> Shape {
    let mut shape: Shape = Vec::new();
    let mut rest = data;
    while let Some(command) = rest.chars().next() {
        let end = rest[1..]
            .find(|c: char| c.is_ascii_uppercase())
            .map_or(rest.len(), |at| at + 1);
        let values: Vec<f32> = rest[1..end]
            .split_ascii_whitespace()
            .filter_map(|value| value.parse().ok())
            .collect();
        rest = &rest[end..];
        if command == 'M' {
            shape.push(Vec::new());
        }
        let Some(line) = shape.last_mut() else {
            break;
        };
        let from = line.last().copied().unwrap_or_default();
        match (command, values.as_slice()) {
            ('M' | 'L', &[x, y]) => line.push((x, y)),
            ('H', &[x]) => line.push((x, from.1)),
            ('V', &[y]) => line.push((from.0, y)),
            ('Q', &[bx, by, x, y]) => {
                line.extend((1..=CURVE_STEPS).map(|step| {
                    let t = step as f32 / CURVE_STEPS as f32;
                    let u = 1.0 - t;
                    let mix = |a, b, c| u * u * a + 2.0 * u * t * b + t * t * c;
                    (mix(from.0, bx, x), mix(from.1, by, y))
                }));
            }
            ('C', &[bx, by, cx, cy, x, y]) => {
                line.extend((1..=CURVE_STEPS).map(|step| {
                    let t = step as f32 / CURVE_STEPS as f32;
                    let u = 1.0 - t;
                    let mix = |a, b, c, d| {
                        u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
                    };
                    (mix(from.0, bx, cx, x), mix(from.1, by, cy, y))
                }));
            }
            _ => debug_assert_eq!(command, 'Z', "unknown logo path command in {data}"),
        }
    }
    shape
}

/// How much of each pixel the shape covers, by the nonzero winding rule.
fn coverage(shape: &Shape, size: usize, scale: f32) -> Vec<f32> {
    let mut cover = vec![0.0; size * size];
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for row in 0..size * ROWS {
        let y = (row as f32 + 0.5) / ROWS as f32 / scale;
        crossings.clear();
        for line in shape {
            for index in 0..line.len() {
                let (a, b) = (line[index], line[(index + 1) % line.len()]);
                if (a.1 <= y) != (b.1 <= y) {
                    let x = a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0);
                    crossings.push((x * scale, if b.1 > a.1 { 1 } else { -1 }));
                }
            }
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let line = &mut cover[row / ROWS * size..][..size];
        let mut winding = 0;
        for pair in crossings.windows(2) {
            winding += pair[0].1;
            if winding == 0 {
                continue;
            }
            let left = pair[0].0.clamp(0.0, size as f32);
            let right = pair[1].0.clamp(0.0, size as f32);
            for (x, pixel) in line
                .iter_mut()
                .enumerate()
                .take(right.ceil() as usize)
                .skip(left as usize)
            {
                let part = right.min(x as f32 + 1.0) - left.max(x as f32);
                *pixel += part.max(0.0) / ROWS as f32;
            }
        }
    }
    cover
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_logo_draws_is_distinct_and_leaves_clear_corners() {
        for size in [16, 24, 32, 48] {
            let all: Vec<_> = IconKind::ALL.iter().map(|kind| kind.bgra(size)).collect();
            for (index, pixels) in all.iter().enumerate() {
                let kind = IconKind::ALL[index];
                assert_eq!(pixels.len(), (size * size * 4) as usize);
                let solid = pixels.chunks_exact(4).filter(|p| p[3] == 255).count();
                assert!(solid > pixels.len() / 4 / 10, "{kind:?} is mostly empty");
                assert_eq!(pixels[pixels.len() - 1], 0, "{kind:?} fills its corner");
                assert!(!all[..index].contains(pixels), "{kind:?} is a copy");
            }
        }
    }

    #[test]
    fn every_tag_is_one_the_drawer_knows() {
        for kind in IconKind::ALL {
            for tag in kind.svg().lines() {
                let known = ["<svg", "<style", "<g", "<clipPath", "</"]
                    .iter()
                    .any(|start| tag.starts_with(start));
                assert!(known || shape(tag).is_some(), "{kind:?}: {tag}");
            }
        }
    }

    #[test]
    fn shapes_cover_what_they_should() {
        let square = shape(r#"<rect x="32" y="32" width="64" height="64" rx="8" fill="x"/>"#);
        let total: f32 = coverage(&square.unwrap(), 128, 1.0).iter().sum();
        assert!(
            (total - (64.0 * 64.0 - 64.0 * 0.8584)).abs() < 8.0,
            "{total}"
        );
        // Two rings turning opposite ways leave a hole.
        let hole = shape(r#"<path d="M0 0H128V128H0ZM32 32V96H96V32Z" fill="x"/>"#).unwrap();
        assert_eq!(coverage(&hole, 128, 1.0)[64 * 128 + 64], 0.0);
        // A stroked fill grows, whichever way it turns.
        for d in ["M32 32H96V96H32Z", "M32 32V96H96V32Z"] {
            let tag = format!(r#"<path d="{d}" fill="x" stroke="x" stroke-width="8"/>"#);
            let cover = coverage(&shape(&tag).unwrap(), 128, 1.0);
            assert!((cover[64 * 128 + 30] - 1.0).abs() < 0.01);
            assert!((cover[64 * 128 + 33] - 1.0).abs() < 0.01);
        }
    }

    #[test]
    fn ico_lists_every_size_and_ends_where_it_says() {
        let ico = IconKind::Mail.ico();
        assert_eq!(&ico[..6], [0, 0, 1, 0, 6, 0]);
        let last = 6 + 5 * 16;
        let word = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(ico[last], 128);
        assert_eq!(word(last + 8) + word(last + 12), ico.len());
    }
}
