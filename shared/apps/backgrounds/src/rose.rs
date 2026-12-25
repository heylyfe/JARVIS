//! Turns a startup's letters into pixels, for the first sign-in and for the
//! pictures.

use crate::paint::Canvas;
use design_tokens::ui::bloom::Frame;
use design_tokens::ui::startup::Startup;

/// Every printable ASCII letter as a mask, one byte per pixel.
pub struct Glyphs {
    pub width: usize,
    pub height: usize,
    /// From space to `~`.
    pub masks: Vec<Vec<u8>>,
}

impl Glyphs {
    /// Plain blocks in place of letters, for tests without a font.
    pub fn blocks(height: usize) -> Self {
        let width = height.div_ceil(2);
        Self {
            width,
            height,
            masks: (0..95).map(|i| vec![i * 2; width * height]).collect(),
        }
    }

    /// The largest grid of letters for a screen, as the startup allows it.
    pub fn grid(&self, width: usize, height: usize) -> Frame {
        Frame::new((width / self.width).max(1), (height / self.height).max(1))
    }

    /// The smallest grid that leaves no edge of a screen bare.
    pub fn cover(&self, width: usize, height: usize) -> Frame {
        Frame::new(width.div_ceil(self.width), height.div_ceil(self.height))
    }
}

/// Draws `frame` with its middle at `x`, `y`. Empty cells leave what is there.
pub fn draw(canvas: &mut Canvas, frame: &Frame, glyphs: &Glyphs, x: isize, y: isize) {
    let left = x - (frame.w * glyphs.width / 2) as isize;
    let top = y - (frame.h * glyphs.height / 2) as isize;
    for (n, cell) in frame.cells.iter().enumerate() {
        if cell.ch == ' ' && cell.bg == [0; 3] {
            continue;
        }
        let mask = &glyphs.masks[(cell.ch as usize).clamp(32, 126) - 32];
        let cx = left + (n % frame.w * glyphs.width) as isize;
        let cy = top + (n / frame.w * glyphs.height) as isize;
        for (i, &ink) in mask.iter().enumerate() {
            let (px, py) = (
                cx + (i % glyphs.width) as isize,
                cy + (i / glyphs.width) as isize,
            );
            if px < 0 || py < 0 || px >= canvas.width as isize || py >= canvas.height as isize {
                continue;
            }
            let at = (py as usize * canvas.width + px as usize) * 3;
            let pixel = &mut canvas.pixels[at..at + 3];
            for (k, value) in pixel.iter_mut().enumerate() {
                let behind = if cell.bg == [0; 3] {
                    *value
                } else {
                    cell.bg[k]
                };
                let (behind, ink) = (u32::from(behind), u32::from(ink));
                *value = ((behind * (255 - ink) + u32::from(cell.rgb[k]) * ink) / 255) as u8;
            }
        }
    }
}

/// The dark behind a startup's picture, from the top to the bottom.
fn dusk(one: Startup) -> [[u8; 3]; 2] {
    let bottom = match one {
        Startup::Bloom => [0x33, 0x14, 0x2B],
        Startup::Dream => [0x0C, 0x18, 0x4A],
        Startup::Cat => [0x33, 0x1E, 0x14],
    };
    [[0x17, 0x17, 0x1B], bottom]
}

/// The startup's still on dark, a little low so a lock screen's clock stays
/// clear.
pub fn still(one: Startup, canvas: &mut Canvas, glyphs: &Glyphs) {
    if one.fills_the_screen() {
        let (w, h) = (canvas.width, canvas.height);
        let frame = one.still(&glyphs.cover(w, h));
        draw(canvas, &frame, glyphs, (w / 2) as isize, (h / 2) as isize);
        return deepen(canvas);
    }
    let [top, bottom] = dusk(one);
    canvas.fade(top, bottom);
    let (w, h) = (canvas.width, canvas.height);
    let wide = match one {
        // The sky and its clouds go from side to side.
        Startup::Dream => w + glyphs.width,
        _ => w.min(h * 3 / 2),
    };
    let grid = glyphs.grid(wide, h * 4 / 5);
    let place = ((w / 2) as isize, (h * 3 / 5) as isize);
    draw(canvas, &one.still(&grid), glyphs, place.0, place.1);
}

/// A bright sky turns blue towards the top, for the lock screen's white clock.
fn deepen(canvas: &mut Canvas) {
    let end = canvas.height * 9 / 20;
    for (y, row) in canvas.pixels.chunks_exact_mut(canvas.width * 3).enumerate() {
        let part = 1.0 - (y as f32 / end.max(1) as f32).min(1.0);
        for (i, value) in row.iter_mut().enumerate() {
            let top = [0.24, 0.40, 0.76][i % 3];
            *value = (f32::from(*value) * (1.0 - part * (1.0 - top))) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_startup_fits_any_screen() {
        // Wide, turned and tiny.
        for (width, height) in [(640, 360), (270, 480), (32, 18)] {
            for one in Startup::ALL {
                let mut canvas = Canvas::new(width, height);
                still(one, &mut canvas, &Glyphs::blocks((height / 90).max(4)));
                let mut bare = Canvas::new(width, height);
                let [top, bottom] = dusk(one);
                bare.fade(top, bottom);
                let what = format!("{one:?} {width}x{height}");
                assert!(canvas.pixels != bare.pixels, "{what} is empty");
                // The top stays free for the lock screen's clock.
                let top = width * 3 * (height / 8);
                assert!(canvas.pixels[..top] == bare.pixels[..top], "{what}");
            }
        }
    }
}
