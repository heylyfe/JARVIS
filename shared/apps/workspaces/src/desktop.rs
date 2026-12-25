use crate::geometry::Rect;
use std::fmt;

/// Opaque window handle (an HWND on Windows).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// Stable `monitorDevicePath` from QueryDisplayConfig.
    pub device_path: String,
    /// Full monitor rectangle, physical pixels.
    pub bounds: Rect,
    /// Work area (without the taskbar), physical pixels.
    pub work_area: Rect,
    /// Effective DPI, 96 = 100 % scaling.
    pub dpi: u32,
    pub primary: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WindowState {
    #[default]
    Normal,
    Maximized,
    Minimized,
}

/// A top-level, visible app window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub id: WindowId,
    /// Full executable path; empty when Windows would not tell us.
    pub exe: String,
    pub class: String,
    pub title: String,
    /// Application id of a Store app, `None` for other programs.
    pub app_id: Option<String>,
    /// Visible frame (DWM extended frame bounds), physical pixels.
    pub frame: Rect,
    /// Covers a whole monitor without a caption (borderless or exclusive).
    pub fullscreen: bool,
    /// Runs elevated and we do not; UIPI blocks moving it from a normal process.
    pub elevated: bool,
    pub state: WindowState,
    /// False when Windows reports the app as hung. Moving a hung window
    /// can block the caller, so it is skipped.
    pub responding: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopError {
    Os(String),
}
impl fmt::Display for DesktopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Os(e) => write!(f, "Windows call failed: {e}"),
        }
    }
}
impl std::error::Error for DesktopError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoveError {
    /// The window closed.
    Gone,
    /// Windows refused (UIPI / access denied).
    AccessDenied,
    Other(String),
}

/// Everything the engine needs from the OS. The Windows backend and
/// [`crate::FakeDesktop`] implement it.
pub trait Desktop {
    /// A Direct3D exclusive-fullscreen app (usually a game) is running.
    fn exclusive_fullscreen_active(&self) -> Result<bool, DesktopError>;
    fn monitors(&self) -> Result<Vec<Monitor>, DesktopError>;
    /// The window with keyboard focus, if it is a normal app window.
    fn foreground(&self) -> Option<WindowId>;
    fn windows(&self) -> Result<Vec<Window>, DesktopError>;
    /// Restore the window if minimised or maximised and put its visible
    /// frame at `frame`.
    fn move_window(&mut self, id: WindowId, frame: Rect) -> Result<(), MoveError>;
    /// Re-read the visible frame.
    fn frame(&self, id: WindowId) -> Result<Rect, MoveError>;
    fn state(&self, id: WindowId) -> Result<WindowState, MoveError>;
    /// Minimise, maximise or restore (used by undo).
    fn set_state(&mut self, id: WindowId, state: WindowState) -> Result<(), MoveError>;
}
