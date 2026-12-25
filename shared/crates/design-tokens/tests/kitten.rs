//! A cat of the person's own. Alone in its file: once taken, it stays.

use design_tokens::ui::bloom::{Frame, STAY};
use design_tokens::ui::startup::{use_kitten, Startup};

fn art(frames: usize, w: usize, h: usize) -> String {
    let rows = |c: &str| format!("{}\n", c.repeat(w)).repeat(h);
    let frame = format!("~\n{}{}", rows("#"), rows("1"));
    format!("000000 408040\n{}", frame.repeat(frames))
}

#[test]
fn a_cat_of_ones_own_fills_the_screen() {
    let c = Frame::new(213, 60);
    let ink = |t| {
        let frame = Startup::Cat.at(&c, t);
        frame.cells.iter().filter(|c| c.ch != ' ').count()
    };
    let (kitten, grass, word) = (art(9, 69, 64), art(1, 208, 32), art(6, 104, 42));
    for wrong in [
        "",
        "=\n",
        &kitten,
        &format!("{kitten}=\n{grass}=\n{kitten}"),
    ] {
        assert!(!use_kitten(wrong.into()));
        assert!(!Startup::Cat.fills_the_screen(), "the drawn cat stays");
    }
    // Saved by Windows' Notepad, it still counts.
    let text = format!("{kitten}=\n{grass}=\n{word}").replace('\n', "\r\n");
    assert!(use_kitten(text));
    assert!(Startup::Cat.fills_the_screen() && !Startup::Dream.fills_the_screen());
    assert!(ink(0.2) <= 1, "it starts dark");
    for (w, h) in [(1, 1), (72, 28), (119, 28), (240, 64), (60, 120)] {
        let c = Frame::new(w, h);
        assert!(Startup::Cat.still(&c).cells.iter().all(|c| c.ch != ' '));
        for i in 0..=(STAY * 5.0) as usize {
            Startup::Cat.at(&c, i as f32 / 5.0);
        }
    }
    let start = std::time::Instant::now();
    (0..24).for_each(|i| assert!(ink(6.0 + i as f32 / 24.0) > 0));
    let limit = if cfg!(debug_assertions) { 400 } else { 41 };
    assert!(start.elapsed().as_millis() / 24 < limit);
}
