//! Game-safe mode: one check that every action runs first. While it says
//! paused, nothing in Workspaces moves, restores or launches anything.

use crate::desktop::{Desktop, DesktopError, WindowState};
use crate::safety::DenyList;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PauseReason {
    /// A Direct3D exclusive-fullscreen app is running.
    ExclusiveFullscreen,
    /// A window from a game folder covers its monitor.
    GameFullscreen { exe: String },
    /// The window in front covers its monitor (borderless games, videos).
    FullscreenInFront { exe: String },
}

impl PauseReason {
    /// Short text for the UI's "paused for game" badge.
    pub fn label(&self) -> String {
        let name = |exe: &str| exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_string();
        match self {
            Self::ExclusiveFullscreen => "Paused for game (fullscreen)".into(),
            Self::GameFullscreen { exe } => format!("Paused for game: {}", name(exe)),
            Self::FullscreenInFront { exe } => format!("Paused: {} is fullscreen", name(exe)),
        }
    }
}

/// `None` = clear to act. Checked by apply, snap, rescue, undo-free
/// context switches and auto-apply, so a game is never disturbed.
pub fn game_pause(
    desk: &dyn Desktop,
    deny: &DenyList,
) -> Result<Option<PauseReason>, DesktopError> {
    if desk.exclusive_fullscreen_active()? {
        return Ok(Some(PauseReason::ExclusiveFullscreen));
    }
    let front = desk.foreground();
    for w in desk.windows()? {
        if !w.fullscreen || w.state == WindowState::Minimized {
            continue;
        }
        if deny.is_game(&w.exe) {
            return Ok(Some(PauseReason::GameFullscreen { exe: w.exe }));
        }
        if front == Some(w.id) {
            return Ok(Some(PauseReason::FullscreenInFront { exe: w.exe }));
        }
    }
    Ok(None)
}
