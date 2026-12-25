//! Windows that were set aside. A parked window is only minimised, so it is
//! always on the taskbar too, whatever happens to this app. What is kept is
//! which ones, and since when.

use crate::atomic_write;
use crate::chats::Program;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use workspaces_core::{game_pause, DenyList, Desktop, Window, WindowId, WindowState};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parked {
    pub window: u64,
    pub program: Program,
    pub exe: String,
    pub title: String,
    /// In milliseconds since 1970.
    pub at: u64,
}

/// Why this window has to stay as it is.
pub fn refusal(window: &Window, deny: &DenyList) -> Option<&'static str> {
    if window.elevated {
        Some("It runs as administrator, so Windows keeps it out of reach.")
    } else if window.fullscreen || deny.denies(&window.exe) {
        Some("Games and fullscreen windows are left alone.")
    } else if window.state == WindowState::Minimized {
        Some("It is minimised already.")
    } else {
        None
    }
}

/// The windows that can be parked or kept in view now.
pub fn choices(desk: &dyn Desktop, deny: &DenyList) -> Result<Vec<Window>, String> {
    if let Some(reason) = game_pause(desk, deny).map_err(|error| error.to_string())? {
        return Err(reason.label());
    }
    let mut windows = desk.windows().map_err(|error| error.to_string())?;
    // One without a title could not be told from others.
    windows.retain(|window| !window.title.is_empty() && refusal(window, deny).is_none());
    Ok(windows)
}

/// The window `id`, if it may be parked or kept in view.
pub fn pick(desk: &dyn Desktop, deny: &DenyList, id: WindowId) -> Result<Window, String> {
    let windows = choices(desk, deny)?;
    let found = windows.into_iter().find(|window| window.id == id);
    found.ok_or_else(|| "That window can't be used for this.".into())
}

/// One small file for each window, so two programs can't undo each other.
#[derive(Clone, Debug)]
pub struct ParkedStore {
    root: PathBuf,
}

impl ParkedStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn for_user() -> Result<Self, String> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        Ok(Self::new(
            PathBuf::from(local).join("LyfeOS").join("Parked"),
        ))
    }

    pub fn add(&self, parked: &Parked) -> Result<(), String> {
        let bytes = serde_json::to_vec(parked).map_err(|error| error.to_string())?;
        let path = self.root.join(format!("{}.json", parked.window));
        atomic_write(&path, &bytes).map_err(|error| error.to_string())
    }

    pub fn forget(&self, window: u64) {
        let _ = fs::remove_file(self.root.join(format!("{window}.json")));
    }

    /// The parked windows, the last one first. One that closed, or came back
    /// from the taskbar, is not `still` parked and is forgotten.
    pub fn load(&self, still: impl Fn(&Parked) -> bool) -> Vec<Parked> {
        let entries = fs::read_dir(&self.root).into_iter().flatten().flatten();
        let mut all = Vec::new();
        for path in entries.map(|entry| entry.path()) {
            if path.extension().is_none_or(|kind| kind != "json") {
                continue;
            }
            let read = fs::read(&path).ok();
            match read.and_then(|bytes| serde_json::from_slice::<Parked>(&bytes).ok()) {
                Some(parked) if still(&parked) => all.push(parked),
                _ => {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        all.sort_by_key(|parked| (std::cmp::Reverse(parked.at), parked.window));
        all
    }
}
