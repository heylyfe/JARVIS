//! Flashcards kept in ordinary notes.
//!
//! A line `question :: answer` in a note tagged `#flashcards` is a card. The
//! notes are only read; what the person knows is kept in `cards.json`, by
//! question, so a card keeps its place when its note is renamed or moved.

use crate::fs::FsBackend;
use crate::vault::frontmatter::{parse_frontmatter, parse_inline_tags};
use crate::vault::Date;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FORMAT_VERSION: u32 = 1;
/// Days until a card comes back, each time it was known.
const STEPS: [i64; 6] = [1, 3, 7, 16, 35, 90];
/// One round stays short; the rest waits for the next one.
pub const ROUND: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub question: String,
    pub answer: String,
    /// The note it comes from, by its path in the vault.
    pub note: String,
}

/// The cards of one note, or none when it is not tagged. Lines in code blocks
/// are examples, not cards.
pub fn cards_in(text: &str) -> Vec<(String, String)> {
    let (mut tags, body) = match parse_frontmatter(text) {
        Some((front, body)) => (front.tags, &text[body..]),
        None => (Vec::new(), text),
    };
    tags.extend(parse_inline_tags(body));
    if !tags.iter().any(|tag| {
        tag.trim_start_matches('#')
            .eq_ignore_ascii_case("flashcards")
    }) {
        return Vec::new();
    }
    let mut cards = Vec::new();
    let mut in_code = false;
    for line in body.lines() {
        let line = line.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
        }
        if in_code {
            continue;
        }
        let line = ["- ", "* ", "+ "]
            .iter()
            .find_map(|marker| line.strip_prefix(marker))
            .unwrap_or(line);
        // With spaces first, so that a question may be about `std::env`.
        let parts = line.split_once(" :: ").or_else(|| line.split_once("::"));
        if let Some((question, answer)) = parts {
            let (question, answer) = (question.trim(), answer.trim());
            if !question.is_empty() && !answer.is_empty() {
                cards.push((question.to_string(), answer.to_string()));
            }
        }
    }
    cards
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Known {
    /// How many times in a row it was known.
    step: usize,
    due: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct CardsFile {
    format_version: u32,
    cards: BTreeMap<String, Known>,
}

/// One round of cards that are due today.
pub struct Deck {
    fs: Arc<dyn FsBackend>,
    path: PathBuf,
    today: Date,
    known: BTreeMap<String, Known>,
    queue: VecDeque<Card>,
    waiting: Vec<Card>,
    total: usize,
}

impl Deck {
    /// A file that can't be read is an error: it is never written over.
    pub fn open(
        fs: Arc<dyn FsBackend>,
        data_dir: &Path,
        cards: Vec<Card>,
        today: Date,
    ) -> io::Result<Self> {
        let path = data_dir.join("cards.json");
        let known = if fs.is_file(&path) {
            let bad = |error: String| io::Error::new(io::ErrorKind::InvalidData, error);
            let file: CardsFile = serde_json::from_slice(&fs.read_all(&path)?)
                .map_err(|error| bad(format!("cards.json is damaged: {error}")))?;
            if file.format_version != FORMAT_VERSION {
                return Err(bad("cards.json is from another version of Notepad".into()));
            }
            file.cards
        } else {
            BTreeMap::new()
        };
        let total = cards.len();
        // Cards seen before come first, the longest overdue at the front.
        let mut due: Vec<(Option<Date>, Card)> = cards
            .into_iter()
            .map(|card| {
                let day = known.get(&card.question);
                (day.and_then(|known| Date::parse_iso(&known.due).ok()), card)
            })
            .filter(|(day, _)| day.is_none_or(|day| day <= today))
            .collect();
        due.sort_by_key(|(day, _)| (day.is_none(), *day));
        let mut deck = Self {
            fs,
            path,
            today,
            known,
            queue: VecDeque::new(),
            waiting: due.into_iter().map(|(_, card)| card).collect(),
            total,
        };
        deck.next_round();
        Ok(deck)
    }

    /// Every card in the notes, due or not.
    pub fn total(&self) -> usize {
        self.total
    }

    /// Left in this round.
    pub fn left(&self) -> usize {
        self.queue.len()
    }

    /// Due today, but not in this round.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    pub fn next_round(&mut self) {
        let round = self.waiting.len().min(ROUND);
        self.queue.extend(self.waiting.drain(..round));
    }

    pub fn current(&self) -> Option<&Card> {
        self.queue.front()
    }

    /// Notes how the current card went and moves on. A card that was not known
    /// comes back at the end of the round. When saving fails, nothing changes.
    pub fn answer(&mut self, knew: bool) -> io::Result<()> {
        let Some(card) = self.queue.front().cloned() else {
            return Ok(());
        };
        let step = self.known.get(&card.question).map_or(0, |known| known.step);
        let days = STEPS[step.min(STEPS.len() - 1)];
        let next = Known {
            step: if knew { step + 1 } else { 0 },
            due: self.today.add_days(if knew { days } else { 0 }).iso(),
        };
        let mut known = self.known.clone();
        known.insert(card.question.clone(), next);
        let file = CardsFile {
            format_version: FORMAT_VERSION,
            cards: known,
        };
        let json = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
        self.fs.write_atomic(&self.path, &json)?;
        self.known = file.cards;
        self.queue.pop_front();
        if !knew {
            self.queue.push_back(card);
        }
        Ok(())
    }
}
