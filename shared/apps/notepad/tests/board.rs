mod common;

use common::test_app;
use notepad::board::{added, cards, moved, Card, Column};
use notepad::fake::FakeFs;
use notepad::fs::FsBackend;
use std::path::Path;
use std::sync::Arc;

const NOTE: &str = "# LyfeOS\n\n## Todo\n\n- [ ] Fix sound\n  - [x] Find it\n  - [ ] Test it\n\n  More words.\n- [ ] Draw icons\n\n## Doing\n\n## Done\n\n- [x] Clock\n\n## Notes\n\n- not a task\n";

fn card(text: &str, name: &str) -> Card {
    let found = cards(text).into_iter().find(|card| card.text == name);
    found.unwrap_or_else(|| panic!("no card {name} in\n{text}"))
}

fn go(text: &str, name: &str, to: Column) -> String {
    moved(text, &card(text, name), to).unwrap()
}

fn columns(text: &str) -> Vec<(Column, String)> {
    let all = cards(text).into_iter();
    all.map(|card| (card.column, card.text)).collect()
}

#[test]
fn headings_are_columns_and_steps_belong_to_their_card() {
    use Column::*;
    let expected = [(Todo, "Fix sound"), (Todo, "Draw icons"), (Done, "Clock")];
    assert_eq!(
        columns(NOTE),
        expected.map(|(column, text)| (column, text.to_string()))
    );
    assert_eq!(card(NOTE, "Fix sound").steps, (1, 2));
    // Other names for the columns, a tick left under Todo, and plain bullets.
    let other = "## To do (2)\n- [x] a\n- b\n### Later\n1. c\n## In progress\n* d\n";
    let expected = [(Done, "a"), (Todo, "b"), (Todo, "c"), (Doing, "d")];
    assert_eq!(
        columns(other),
        expected.map(|(column, text)| (column, text.to_string()))
    );
}

#[test]
fn moving_a_card_takes_its_lines_along_and_leaves_the_rest() {
    let doing = go(NOTE, "Fix sound", Column::Doing);
    assert_eq!(doing, "# LyfeOS\n\n## Todo\n\n- [ ] Draw icons\n\n## Doing\n\n- [ ] Fix sound\n  - [x] Find it\n  - [ ] Test it\n\n  More words.\n\n## Done\n\n- [x] Clock\n\n## Notes\n\n- not a task\n");
    let done = go(&doing, "Fix sound", Column::Done);
    assert!(done.contains("- [x] Clock\n- [x] Fix sound\n  - [x] Find it\n  - [ ] Test it\n"));
    // Back again: only the order in Todo is new.
    let back = go(&done, "Fix sound", Column::Todo);
    assert!(back.contains("## Todo\n\n- [ ] Draw icons\n- [ ] Fix sound\n"));
    assert_eq!(cards(&back).len(), 3);
    // An old card is refused, not guessed.
    assert_eq!(
        moved(&done, &card(NOTE, "Draw icons"), Column::Done),
        None,
        "it was on another line"
    );
}

#[test]
fn without_headings_only_the_box_changes() {
    let text = "Shopping\r\n- [ ] milk\r\n- [ ] bread";
    let doing = go(text, "milk", Column::Doing);
    assert_eq!(doing, "Shopping\r\n- [/] milk\r\n- [ ] bread");
    assert_eq!(cards(&doing)[0].column, Column::Doing);
    let done = go(&doing, "milk", Column::Done);
    assert_eq!(done, "Shopping\r\n- [x] milk\r\n- [ ] bread");
    assert_eq!(go(&done, "milk", Column::Todo), text);
    assert_eq!(
        added(text, " eggs\nand tea "),
        format!("{text}\r\n- [ ] eggs and tea")
    );
}

#[test]
fn a_missing_column_is_made_in_its_place() {
    let text = "## Todo\n- [ ] a\n\n## Done\n- [x] b";
    let doing = go(text, "a", Column::Doing);
    assert_eq!(doing, "## Todo\n\n## Doing\n\n- [ ] a\n\n## Done\n- [x] b");
    let done = go("## Todo\r\n- [ ] a\r\n", "a", Column::Done);
    assert_eq!(done, "## Todo\r\n\r\n## Done\r\n\r\n- [x] a\r\n");
    assert_eq!(added("", "first"), "## Todo\n\n- [ ] first\n");
    assert_eq!(
        added("# Plan\n", "first"),
        "# Plan\n\n## Todo\n\n- [ ] first\n"
    );
}

#[test]
fn each_part_of_a_note_keeps_its_own_columns() {
    let text =
        "# One\n## Todo\n- [ ] a\n## Done\n- [x] b\n# Two\n## Todo\n- [ ] c\n## Done\n- [x] d\n";
    assert!(go(text, "c", Column::Done).ends_with("## Done\n- [x] d\n- [x] c\n"));
    assert!(go(text, "a", Column::Done).contains("- [x] b\n- [x] a\n\n# Two"));
}

#[test]
fn examples_and_settings_are_not_cards() {
    let text = "---\ntags:\n- [ ] no\n---\n```\n- [ ] no\n```\n- [ ] yes\n- [ ] \n";
    assert_eq!(columns(text), [(Column::Todo, "yes".to_string())]);
}

#[test]
fn random_moves_never_lose_a_line() {
    let mut random = common::Rng::new(7);
    let start = "intro\n\n## Todo\n- [ ] a\n\n  a more\n- [ ] b\n    - [ ] b1\n\n\n## Later\ntext\n### Done\n- c\n\n## Notes\nlast";
    let mut text = start.to_string();
    for _ in 0..500 {
        let all = cards(&text);
        let card = &all[random.below(all.len())];
        let to = Column::ALL[random.below(3)];
        text = moved(&text, card, to).unwrap();
        let mut names: Vec<_> = cards(&text).into_iter().map(|card| card.text).collect();
        names.sort();
        assert_eq!(names, ["a", "b", "c"], "{text}");
        for line in [
            "intro", "a more", "b1", "## Later", "text", "## Notes", "last",
        ] {
            assert_eq!(text.matches(line).count(), 1, "{line} in\n{text}");
        }
        assert!(text.len() < 400, "it keeps growing:\n{text}");
    }
}

#[test]
fn the_file_is_saved_followed_and_never_overwritten() {
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/p/TODO.md");
    let read = || String::from_utf8(fs.read_all(path).unwrap()).unwrap();
    fs.put_file_direct(path, NOTE.as_bytes());
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(path).unwrap();
    let clock = card(NOTE, "Clock");
    app.board_move(id, &clock, Column::Doing).unwrap();
    assert!(read().contains("## Doing\n\n- [ ] Clock\n"));
    assert!(app.can_undo_board(id));
    assert!(app.board_undo(id).unwrap());
    assert_eq!(read(), NOTE);
    assert!(!app.board_undo(id).unwrap());

    // An agent adds a card at the top. Its text stays, and the old place of
    // a card is refused.
    let theirs = NOTE.replace("## Todo\n\n", "## Todo\n\n- [ ] Theirs\n");
    fs.put_file_direct(path, theirs.as_bytes());
    assert!(app.board_move(id, &clock, Column::Todo).is_err());
    assert_eq!(read(), theirs);
    assert_eq!(app.board_cards(id).unwrap().len(), 4);
    assert!(!app.follow_file(id).unwrap());

    // Text typed in the window is not saved by the board, nor thrown away.
    app.set_caret(id, 0).unwrap();
    app.insert_text(id, "typed ").unwrap();
    app.board_add(id, "Mine").unwrap();
    assert_eq!(read(), theirs);
    fs.put_file_direct(path, b"- [ ] other\n");
    assert!(app.board_add(id, "More").is_err());
    assert_eq!(read(), "- [ ] other\n");
    let text = app.tab_mut(id).unwrap().buffer.text().unwrap();
    assert!(text.starts_with("typed ") && text.contains("- [ ] Mine\n"));
}
