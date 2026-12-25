//! A cat of the person's own, from the folder with the photos.

use backgrounds_core::{own_cat, paint::Canvas, rose};
use design_tokens::ui::startup::Startup;

#[test]
fn an_own_cat_covers_every_edge_and_leaves_room_for_the_clock() {
    let folder = std::env::temp_dir().join(format!("own-cat-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    assert!(!own_cat(&folder), "no file, no other cat");
    let art = |n: usize| format!("ffffff 408040\n{}", "~\n##\n11\n".repeat(n));
    let text = [art(9), art(1), art(6)].join("=\n");
    std::fs::write(folder.join("startup-cat.txt"), text).unwrap();
    assert!(own_cat(&folder));
    std::fs::remove_dir_all(&folder).unwrap();

    for (width, height) in [(643, 361), (270, 480), (32, 18)] {
        let mut canvas = Canvas::new(width, height);
        rose::still(Startup::Cat, &mut canvas, &rose::Glyphs::blocks(8));
        assert!(canvas.pixels.chunks(3).all(|p| p != [0; 3]), "bare edge");
        // Dark enough for a white clock.
        let top = &canvas.pixels[..width * 3 * (height / 8)];
        assert!(top.chunks(3).all(|p| p[0] < 150 && p[1] < 170));
    }
}
