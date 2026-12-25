use notepad::cards::{cards_in, Card, Deck, ROUND};
use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::fs::FsBackend;
use notepad::vault::Date;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn day(text: &str) -> Date {
    Date::parse_iso(text).unwrap()
}

fn cards(count: usize) -> Vec<Card> {
    (0..count)
        .map(|index| Card {
            question: format!("q{index}"),
            answer: format!("a{index}"),
            note: "N.md".into(),
        })
        .collect()
}

fn open(fs: &Arc<FakeFs>, count: usize, today: &str) -> Deck {
    Deck::open(fs.clone(), Path::new("/data"), cards(count), day(today)).unwrap()
}

#[test]
fn only_tagged_notes_have_cards() {
    assert!(cards_in("cat :: 猫").is_empty());
    let text =
        "# Words #flashcards\r\n- cat :: 猫\r\ndog::犬\r\nWhat is `std::env`? :: a module\r\n\
                ```\r\nno :: card\r\n```\r\nempty ::\r\n:: empty\r\nplain line\r\n";
    let found = cards_in(text);
    let pairs: Vec<_> = found
        .iter()
        .map(|(q, a)| (q.as_str(), a.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("cat", "猫"),
            ("dog", "犬"),
            ("What is `std::env`?", "a module")
        ]
    );
    assert_eq!(
        cards_in("---\ntags: [flashcards]\n---\ncat :: 猫\n").len(),
        1
    );
}

#[test]
fn a_known_card_comes_back_later_each_time() {
    let fs = Arc::new(FakeFs::new());
    for (today, still_away) in [
        ("2026-01-01", "2026-01-01"),
        ("2026-01-02", "2026-01-04"),
        ("2026-01-05", "2026-01-11"),
        ("2026-01-12", "2026-01-27"),
    ] {
        let mut deck = open(&fs, 1, today);
        assert_eq!(deck.left(), 1, "{today}");
        deck.answer(true).unwrap();
        assert_eq!(deck.left(), 0);
        assert_eq!(open(&fs, 1, still_away).left(), 0, "{still_away}");
    }
    // Forgotten: it starts from the first step again, the same day.
    let mut deck = open(&fs, 1, "2026-01-28");
    deck.answer(false).unwrap();
    assert_eq!(deck.left(), 1);
    deck.answer(true).unwrap();
    assert_eq!(open(&fs, 1, "2026-01-29").left(), 1);
}

#[test]
fn a_round_is_short_and_overdue_cards_come_first() {
    let fs = Arc::new(FakeFs::new());
    let mut deck = open(&fs, 1, "2026-01-01");
    deck.answer(true).unwrap();
    let mut all = cards(30);
    all.reverse();
    let mut deck = Deck::open(fs, Path::new("/data"), all, day("2026-02-01")).unwrap();
    assert_eq!(deck.current().unwrap().question, "q0");
    assert_eq!((deck.left(), deck.waiting()), (ROUND, 10));
    for _ in 0..ROUND {
        deck.answer(true).unwrap();
    }
    assert!(deck.current().is_none());
    deck.next_round();
    assert_eq!((deck.left(), deck.waiting()), (10, 0));
}

#[test]
fn a_damaged_file_is_never_written_over() {
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/data/cards.json");
    for bytes in [&b"{ nope"[..], br#"{"format_version":9,"cards":{}}"#] {
        fs.put_file_direct(path, bytes);
        assert!(Deck::open(fs.clone(), Path::new("/data"), cards(1), day("2026-01-01")).is_err());
        assert_eq!(fs.read_all(path).unwrap(), bytes);
    }
}

#[test]
fn the_vault_gives_its_cards_and_open_notes_count_as_on_screen() {
    let fs = Arc::new(FakeFs::new());
    // With its drive on Windows, as every vault has.
    let vault = std::path::absolute("/vault").unwrap();
    fs.put_file_direct(&vault.join("A.md"), "#flashcards\ncat :: 猫\n".as_bytes());
    fs.put_file_direct(&vault.join("B.md"), b"not :: tagged\n");
    let mut config = Config::for_data_dir(PathBuf::from("/data"));
    config.default_vault = vault;
    let mut app = App::new(fs, config);
    app.open_default_vault().unwrap();
    let id = app.open_vault_note("A.md").unwrap();
    app.insert_text(id, "one :: 一\n").unwrap();
    let cards = app.vault_cards().unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[1].note, "A.md");
}
