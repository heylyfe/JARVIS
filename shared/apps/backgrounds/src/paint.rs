//! A picture in memory, for the flower.

pub type Rgb = [u8; 3];

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    /// RGB, top row first.
    pub pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height * 3],
        }
    }

    /// Goes from one colour at the top to another at the bottom.
    pub fn fade(&mut self, top: Rgb, bottom: Rgb) {
        // A fixed pattern hides the steps in a slow colour change.
        const DITHER: [f32; 16] = [
            0., 8., 2., 10., 12., 4., 14., 6., 3., 11., 1., 9., 15., 7., 13., 5.,
        ];
        for (i, pixel) in self.pixels.chunks_exact_mut(3).enumerate() {
            let (x, y) = (i % self.width, i / self.width);
            let t = y as f32 / self.height as f32;
            let nudge = (DITHER[y % 4 * 4 + x % 4] + 0.5) / 16.0;
            for (k, value) in pixel.iter_mut().enumerate() {
                let (a, b) = (f32::from(top[k]), f32::from(bottom[k]));
                *value = (a + (b - a) * t + nudge) as u8;
            }
        }
    }

    /// As Windows wants it: `0x00RRGGBB`.
    pub fn copy_to(&self, out: &mut [u32]) {
        for (to, p) in out.iter_mut().zip(self.pixels.chunks_exact(3)) {
            *to = u32::from_be_bytes([0, p[0], p[1], p[2]]);
        }
    }

    pub fn png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().expect("a vector takes any bytes");
        writer
            .write_image_data(&self.pixels)
            .expect("the size matches");
        drop(writer);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_reads_back() {
        let mut canvas = Canvas::new(64, 36);
        canvas.fade([10, 20, 30], [200, 100, 50]);
        let png = canvas.png();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert!(pixels == canvas.pixels);
    }
}
