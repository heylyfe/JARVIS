//! How each sticky note looks and where it sits, kept beside the Daily data so
//! the notes themselves stay plain Markdown.

use crate::notes::NoteColor;
use crate::storage::atomic_write;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteWindow {
    pub color: NoteColor,
    pub on_top: bool,
    /// Comes back when Notes starts.
    pub open: bool,
    /// Left, top, right, bottom of the window when it is not maximised.
    pub place: Option<[i32; 4]>,
}

pub struct NoteWindows {
    file: PathBuf,
}

impl NoteWindows {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            file: data_dir.join("note-windows.json"),
        }
    }

    /// An entry that cannot be read starts over; it only holds looks.
    fn load(&self) -> BTreeMap<String, NoteWindow> {
        let entries: BTreeMap<String, serde_json::Value> = fs::read(&self.file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        entries
            .into_iter()
            .filter_map(|(path, value)| Some((path, serde_json::from_value(value).ok()?)))
            .collect()
    }

    fn store(&self, windows: &BTreeMap<String, NoteWindow>) -> io::Result<()> {
        atomic_write(&self.file, &serde_json::to_vec_pretty(windows)?)
    }

    pub fn get(&self, path: &str) -> NoteWindow {
        self.load().remove(path).unwrap_or_default()
    }

    pub fn set(&self, path: &str, window: &NoteWindow) -> io::Result<()> {
        let mut windows = self.load();
        if windows.get(path) == Some(window) {
            return Ok(());
        }
        windows.insert(path.to_owned(), window.clone());
        self.store(&windows)
    }

    pub fn forget(&self, path: &str) -> io::Result<()> {
        let mut windows = self.load();
        match windows.remove(path) {
            Some(_) => self.store(&windows),
            None => Ok(()),
        }
    }

    pub fn open_notes(&self) -> Vec<String> {
        self.load()
            .into_iter()
            .filter(|(_, window)| window.open)
            .map(|(path, _)| path)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_survive_a_restart_and_a_damaged_entry_only_loses_itself() {
        let dir = std::env::temp_dir().join(format!("note-windows-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let windows = NoteWindows::new(&dir);
        assert_eq!(windows.get("a.md"), NoteWindow::default());
        let mint = NoteWindow {
            color: NoteColor::Mint,
            on_top: true,
            open: true,
            place: Some([-900, 10, -560, 430]),
        };
        windows.set("a.md", &mint).unwrap();
        windows.set("b.md", &NoteWindow::default()).unwrap();
        let again = NoteWindows::new(&dir);
        assert_eq!(again.get("a.md"), mint);
        assert_eq!(again.open_notes(), ["a.md"]);

        let file = dir.join("note-windows.json");
        let damaged = fs::read_to_string(&file).unwrap().replace("Theme", "Plaid");
        fs::write(&file, damaged).unwrap();
        assert_eq!(again.get("a.md"), mint);
        assert_eq!(again.get("b.md"), NoteWindow::default());

        again.forget("a.md").unwrap();
        assert!(again.open_notes().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
