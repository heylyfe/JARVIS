//! ASCII pictures for empty windows. Made from our own drawings with
//! Grainrad (see `art/README.md`); decoration only, so a window that has no
//! room for one simply leaves it out.

use super::{Metrics, Rect, UiTheme};
use crate::{Rgb, TokenSet};

/// Two layers on the same grid: spaces in one leave room for the other.
/// Each file holds a few frames of the same size.
#[derive(Debug, Clone, Copy)]
pub struct Art {
    ink: &'static str,
    rose: &'static str,
    /// One turn of the loop. The last frame is the picture at rest, and the
    /// first follows on from it.
    order: &'static [usize],
}

/// How long one step of a movement stays on screen.
pub const STEP_MS: u32 = 120;

macro_rules! art {
    ($name:literal, $order:expr) => {
        Art {
            ink: include_str!(concat!("../../art/", $name, ".ink.txt")),
            rose: include_str!(concat!("../../art/", $name, ".rose.txt")),
            order: &$order,
        }
    };
}

/// Mail: a stamped letter slides into its envelope and out again.
pub const ENVELOPE: Art = art!(
    "envelope",
    [
        8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 0, 0, 1, 2, 3, 4, 5,
        6, 7, 8
    ]
);
/// Preview: the sun sets behind a framed Mount Fuji and comes up again.
pub const PICTURE: Art = art!(
    "picture",
    [
        9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 8, 8, 7, 7, 6, 6, 5, 5, 4, 4, 3, 3, 2, 2, 1, 1, 0,
        0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9
    ]
);
/// Media: a record turns.
pub const RECORD: Art = art!("record", [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0]);
/// Launcher, nothing found: a beckoning cat waves twice, then blinks.
pub const CAT: Art = art!(
    "cat",
    [
        0, 0, 0, 1, 2, 3, 4, 4, 3, 2, 1, 0, 0, 1, 2, 3, 4, 4, 3, 2, 1, 0, 0, 0, 0, 0, 0, 5, 0, 0,
        0, 0
    ]
);

/// Row heights at 96 DPI: smaller is mush, larger is a poster.
const LINE: std::ops::RangeInclusive<i32> = 8..=12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtLayout {
    pub rect: Rect,
    pub line: i32,
    pub cell: i32,
}

impl Art {
    /// Columns and rows.
    pub fn size(&self) -> (i32, i32) {
        let lines = self.ink.lines().chain(self.rose.lines());
        let columns = lines.map(str::len).max().unwrap_or(0);
        (columns as i32, self.layers(None).0.lines().count() as i32)
    }

    /// Ink and rose at a step of the loop; at rest for `None`.
    pub fn layers(&self, step: Option<usize>) -> (&'static str, &'static str) {
        let last = self.order[self.order.len() - 1];
        let frame = step.map(|step| self.order[step % self.order.len()]);
        // Split on the `~` line itself: a Windows checkout embeds the art with
        // CRLF line endings, and "~\n" would not match there.
        let part = |layer: &'static str| {
            layer
                .split('~')
                .enumerate()
                .map(|(index, part)| {
                    if index == 0 {
                        // The first frame has no `~` before it, so a blank
                        // first row is part of the drawing.
                        part
                    } else {
                        part.strip_prefix("\r\n")
                            .or_else(|| part.strip_prefix('\n'))
                            .unwrap_or(part)
                    }
                })
                .nth(frame.unwrap_or(last))
        };
        (part(self.ink).unwrap_or(""), part(self.rose).unwrap_or(""))
    }

    /// The steps in one turn of the loop.
    pub fn steps(&self) -> usize {
        self.order.len()
    }

    /// The largest size that fits, centred in `area`, or `None` without room.
    pub fn layout(&self, area: Rect, dpi: u32) -> Option<ArtLayout> {
        let (columns, rows) = self.size();
        let (wide, high) = (area.right - area.left, area.bottom - area.top);
        let (least, most) = (
            Metrics::scale(*LINE.start(), dpi),
            Metrics::scale(*LINE.end(), dpi),
        );
        // Grainrad's cells are 0.6 as wide as they are high.
        let cell = |line: i32| (line * 3 + 2) / 5;
        let line = (least..=most)
            .rev()
            .find(|&line| cell(line) * columns <= wide && line * rows <= high)?;
        let cell = cell(line);
        let left = area.left + (wide - cell * columns) / 2;
        let top = area.top + (high - line * rows) / 2;
        Some(ArtLayout {
            rect: Rect {
                left,
                top,
                right: left + cell * columns,
                bottom: top + line * rows,
            },
            line,
            cell,
        })
    }
}

/// Ink and rose for a theme. High contrast keeps to the text colour.
pub fn art_colors(theme: UiTheme) -> (Rgb, Rgb) {
    if theme.name == "high-contrast" {
        return (theme.text, theme.text);
    }
    let rose = TokenSet::embedded().palette_color("rose");
    (theme.text_muted, rose.unwrap_or(theme.text_muted))
}

#[cfg(test)]
mod tests {
    use super::Art;

    #[test]
    fn layers_read_crlf_frames() {
        let art = Art {
            ink: "A\r\n~\r\nB\r\n",
            rose: "r\r\n~\r\ns\r\n",
            order: &[0, 1],
        };
        assert_eq!(art.layers(Some(0)), ("A\r\n", "r\r\n"));
        assert_eq!(art.layers(Some(1)), ("B\r\n", "s\r\n"));
        assert_eq!(art.layers(None), ("B\r\n", "s\r\n"));
        assert_eq!(art.size(), (1, 1));
    }
}
