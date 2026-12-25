//! The question before a message goes out. The message lies on paper, exactly
//! as it will be sent; everything else around it is JARVIS's own dark surface.

use design_tokens::Rgb;

use crate::paint::{rounded_rect, Canvas, Colors, TextRun, TOP_MARGIN};

/// What Echo is about to send, and to whom.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SendCard {
    /// An answer counts only for the card with this number.
    pub id: u64,
    /// "To", "Subject" and so on, with what stands there.
    pub rows: Vec<(&'static str, String)>,
    pub text: String,
    /// What the person has to check themselves.
    pub notes: Vec<&'static str>,
}

const WIDTH: f32 = 460.0;
const SIDE: f32 = 8.0;
const PAD: f32 = 20.0;
const LABEL: f32 = 64.0;
const SHEET_PAD: f32 = 14.0;
const BUTTON: f32 = 36.0;
const TITLE: &str = "Send this?";
const FOOT: &str = "Not sent until you press Send.";
/// Echo's own clicks carry this mark, and never answer a question of ours.
/// The same number as `EVENT_TAG` in Echo's client.
pub const ECHO_INPUT: isize = 0x05C7_D1FE;

/// In the order of the buttons: the first one sends.
pub const SEND: usize = 0;
const BUTTONS: [(&str, f32); 2] = [("Send", 92.0), ("Don't send", 108.0)];

pub struct CardLayout {
    pub width: u32,
    pub height: u32,
    /// Left, top, right, bottom in the canvas.
    pub sheet: [i32; 4],
    pub buttons: [[i32; 4]; 2],
    pub texts: Vec<TextRun>,
}

impl SendCard {
    /// Places everything. `measure` tells how high a text gets at this letter
    /// size (in DIP) and width (in pixels). At most `max_height` pixels high.
    pub fn layout(
        &self,
        scale: f32,
        max_height: u32,
        colors: &Colors,
        mut measure: impl FnMut(&str, f32, i32) -> i32,
    ) -> CardLayout {
        let u = |dip: f32| (dip * scale).round() as i32;
        let (left, right) = (u(SIDE + PAD), u(SIDE + WIDTH - PAD));
        let mut texts = Vec::new();
        let mut run = |text: &str, rect, height, color, center| {
            texts.push(TextRun {
                text: text.to_string(),
                rect,
                height,
                color,
                center,
            });
        };
        let mut y = u(TOP_MARGIN + 16.0);
        let title = measure(TITLE, 18.0, right - left);
        run(
            TITLE,
            [left, y, right, y + title],
            18.0,
            colors.glyph,
            false,
        );
        y += title + u(12.0);
        for (label, value) in &self.rows {
            let from = left + u(LABEL);
            let height = measure(value, 14.0, right - from);
            run(
                label,
                [left, y, from, y + height],
                14.0,
                colors.muted,
                false,
            );
            run(
                value,
                [from, y, right, y + height],
                14.0,
                colors.glyph,
                false,
            );
            y += height + u(6.0);
        }
        y += u(6.0);

        // The notes and buttons are always there, so the message gets the rest.
        let width = right - left;
        let mut notes: Vec<String> = self.notes.iter().map(|note| note.to_string()).collect();
        let below = |notes: &[String], measure: &mut dyn FnMut(&str, f32, i32) -> i32| {
            let notes: i32 = notes
                .iter()
                .map(|note| measure(note, 13.0, width) + u(6.0))
                .sum();
            u(12.0) + notes + u(6.0) + u(BUTTON) + u(16.0) + u(SIDE)
        };
        let inner = width - 2 * u(SHEET_PAD);
        let mut text = self.text.clone();
        let mut high = measure(&text, 15.0, inner);
        let mut room = max_height as i32 - y - 2 * u(SHEET_PAD) - below(&notes, &mut measure);
        if high > room {
            notes.push("The message is longer than this card. Read the rest in the window.".into());
            room = max_height as i32 - y - 2 * u(SHEET_PAD) - below(&notes, &mut measure);
            let letters: Vec<char> = self.text.chars().collect();
            let cut = |count: usize| letters[..count].iter().collect::<String>() + "…";
            let (mut fits, mut over) = (0, letters.len());
            while over - fits > 1 {
                let middle = (fits + over) / 2;
                match measure(&cut(middle), 15.0, inner) <= room {
                    true => fits = middle,
                    false => over = middle,
                }
            }
            text = cut(fits);
            high = measure(&text, 15.0, inner);
        }
        let sheet = [left, y, right, y + high + 2 * u(SHEET_PAD)];
        let inside = [
            left + u(SHEET_PAD),
            y + u(SHEET_PAD),
            right - u(SHEET_PAD),
            y + u(SHEET_PAD) + high,
        ];
        run(&text, inside, 15.0, colors.surface, false);
        y = sheet[3] + u(12.0);
        for note in &notes {
            let height = measure(note, 13.0, width);
            run(
                note,
                [left, y, right, y + height],
                13.0,
                colors.warning,
                false,
            );
            y += height + u(6.0);
        }
        y += u(6.0);
        let mut edge = right;
        let buttons = BUTTONS.map(|(words, wide)| {
            let rect = [edge - u(wide), y, edge, y + u(BUTTON)];
            edge = rect[0] - u(8.0);
            let color = if words == BUTTONS[SEND].0 {
                colors.surface
            } else {
                colors.glyph
            };
            run(words, rect, 14.0, color, true);
            rect
        });
        let beside = edge - left;
        let foot = measure(FOOT, 12.0, beside);
        let from = y + (u(BUTTON) - foot) / 2;
        run(
            FOOT,
            [left, from, left + beside, from + foot],
            12.0,
            colors.muted,
            false,
        );
        y += u(BUTTON) + u(16.0);
        CardLayout {
            width: u(WIDTH + 2.0 * SIDE) as u32,
            height: (y + u(SIDE)) as u32,
            sheet,
            buttons,
            texts,
        }
    }
}

/// Everything but the letters.
pub fn paint_send_card(layout: &CardLayout, scale: f32, colors: &Colors) -> Canvas {
    let mut canvas = Canvas {
        width: layout.width,
        height: layout.height,
        pixels: vec![0; (layout.width * layout.height * 4) as usize],
    };
    let edge = SIDE * scale;
    let card = [
        edge,
        TOP_MARGIN * scale,
        layout.width as f32 - edge,
        layout.height as f32 - edge,
    ];
    let mut fill = |rect: [f32; 4], radius: f32, inset: f32, color: Rgb| {
        canvas.fill_box(rect, radius * scale, inset * scale, color);
    };
    fill(card, 16.0, 0.0, colors.border);
    fill(card, 16.0, 1.0, colors.surface);
    fill(layout.sheet.map(|edge| edge as f32), 6.0, 0.0, colors.glyph);
    let [send, keep] = layout.buttons.map(|rect| rect.map(|edge| edge as f32));
    fill(send, 18.0, 0.0, colors.mark);
    fill(keep, 18.0, 0.0, colors.muted);
    fill(keep, 18.0, 1.0, colors.surface);
    canvas
}

impl Canvas {
    fn fill_box(
        &mut self,
        [left, top, right, bottom]: [f32; 4],
        radius: f32,
        inset: f32,
        color: Rgb,
    ) {
        let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
        let (hw, hh) = ((right - left) / 2.0 - inset, (bottom - top) / 2.0 - inset);
        self.fill(color, 1.0, |x, y| {
            rounded_rect(x - cx, y - cy, hw, hh, radius - inset)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 7 DIP a letter, and lines of 1.4 times their size.
    fn measure(scale: f32) -> impl FnMut(&str, f32, i32) -> i32 {
        move |text, height, width| {
            let letters = (width as f32 / (7.0 * scale)).max(1.0) as usize;
            let lines: usize = text
                .split('\n')
                .map(|line| line.chars().count().div_ceil(letters).max(1))
                .sum();
            (lines as f32 * height * 1.4 * scale).ceil() as i32
        }
    }

    #[test]
    fn everything_fits_and_a_long_message_says_that_it_goes_on() {
        let colors = Colors::from_tokens();
        for (text, cut) in [("Hi".to_string(), false), ("many words ".repeat(900), true)] {
            let card = SendCard {
                id: 1,
                rows: vec![("To", "@bob".into()), ("In", "Discord".into())],
                text: text.clone(),
                notes: vec!["Check the window."],
            };
            for scale in [1.0, 1.5, 2.0] {
                let layout = card.layout(scale, 1000, &colors, measure(scale));
                assert!(layout.height <= 1000, "{}", layout.height);
                assert_eq!(layout.texts.iter().any(|run| run.text == text), !cut);
                assert_eq!(
                    layout
                        .texts
                        .iter()
                        .any(|run| run.text.contains("longer than this card")),
                    cut
                );
                let mut last = 0;
                for run in &layout.texts {
                    let [left, top, right, bottom] = run.rect;
                    assert!(left < right && top < bottom, "{run:?}");
                    assert!(right <= layout.width as i32 && bottom <= layout.height as i32);
                    assert!(top >= last || run.rect[0] > 0);
                    last = top;
                }
                let [send, keep] = layout.buttons;
                assert!(keep[2] < send[0], "the buttons do not touch");
                assert!(send[1] >= layout.sheet[3], "nor the message");
                let canvas = paint_send_card(&layout, scale, &colors);
                let at = |x: i32, y: i32| {
                    let i = ((y as u32 * canvas.width + x as u32) * 4) as usize;
                    [canvas.pixels[i + 2], canvas.pixels[i + 1], canvas.pixels[i]]
                };
                let of = |color: Rgb| [color.r, color.g, color.b];
                assert_eq!(
                    at(layout.sheet[0] + 20, layout.sheet[1] + 4),
                    of(colors.glyph)
                );
                assert_eq!(at(send[0] + 24, send[1] + 4), of(colors.mark));
            }
        }
    }
}
