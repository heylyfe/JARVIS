#![allow(dead_code)]

//! Shared test utilities: a deterministic PRNG for property tests and
//! helpers for building apps/vaults on the fake file system.

use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::vault::Vault;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `/note.md` is not a full path on Windows, `C:/note.md` is.
pub fn abs(path: &str) -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        format!("C:{path}")
    } else {
        path.to_owned()
    })
}

/// xorshift64* — deterministic, tiny, good enough for property tests.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }

    pub fn range(&mut self, lo: usize, hi: usize) -> usize {
        if hi <= lo {
            lo
        } else {
            lo + self.below(hi - lo)
        }
    }

    pub fn chance(&mut self, numerator: u32, denominator: u32) -> bool {
        (self.next() % denominator as u64) < numerator as u64
    }

    /// A varied alphabet: ASCII, accents, CJK, emoji (surrogate pairs in
    /// UTF-16), and line breaks.
    pub fn pick_char(&mut self) -> char {
        const CHARS: &[char] = &[
            'a', 'b', 'c', 'x', 'y', 'z', 'A', 'B', '0', '1', '9', ' ', '.', ',', '\n', '\r', 'é',
            'ü', '€', '中', '文', '日', '🦊', '🎉', '\t', '#', '[', ']', '~',
        ];
        CHARS[self.below(CHARS.len())]
    }

    pub fn pick_text(&mut self, max_len: usize) -> String {
        let len = self.below(max_len.max(1));
        (0..len).map(|_| self.pick_char()).collect()
    }
}

pub fn test_app(fs: &Arc<FakeFs>, data_dir: &str) -> App {
    let config = Config::for_data_dir(PathBuf::from(data_dir));
    let mut app = App::new(fs.clone(), config);
    app.set_clock(Some(1_000_000));
    app
}

pub fn test_vault(fs: &Arc<FakeFs>, root: &str, cache: &str) -> Vault {
    let mut vault = Vault::open(fs.clone(), Path::new(root), Path::new(cache)).expect("vault open");
    vault.set_clock(Some(1_700_000_000_000));
    vault
}

/// A reference model of a text buffer as a Vec<char>.
#[derive(Default)]
pub struct RefText {
    pub chars: Vec<char>,
}

impl RefText {
    pub fn from_str(s: &str) -> Self {
        Self {
            chars: s.chars().collect(),
        }
    }

    pub fn insert(&mut self, pos: usize, text: &str) {
        let pos = pos.min(self.chars.len());
        let inserted: Vec<char> = text.chars().collect();
        self.chars.splice(pos..pos, inserted);
    }

    pub fn delete(&mut self, start: usize, end: usize) {
        let start = start.min(self.chars.len());
        let end = end.min(self.chars.len()).max(start);
        self.chars.drain(start..end);
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }
}
