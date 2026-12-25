//! Workspaces core: FancyZones-inspired window layouts across monitors.
//!
//! Layouts are applied on explicit user action, or when the monitors
//! change and the workspace opted in. The engine moves windows through the
//! [`Desktop`] trait, re-reads every window afterwards and reports what
//! really happened. See docs/workspaces/DESIGN.md.

mod animation;
mod apply;
mod desktop;
mod echo;
mod fake;
mod game;
mod geometry;
mod layout;
mod open;
mod profiles;
mod project;
mod rescue;
mod safety;
mod saved;
mod smart;
mod snapshot;
mod topology;
mod workspace;

#[cfg(windows)]
mod windows;

pub use animation::{ease_standard, layout_preview, plan_motion, MotionSpec, PreviewFrame};
pub use apply::{
    apply, execute, plan, zone_rects, ApplyError, ApplyReport, Outcome, Plan, PlannedMove,
    SkipReason, WindowResult, TOLERANCE_PX,
};
pub use desktop::{Desktop, DesktopError, Monitor, MoveError, Window, WindowId, WindowState};
pub use echo::{EchoAgent, EchoMode};
pub use fake::{FakeDesktop, FakeWindow, HeadlessDesktop};
pub use game::{game_pause, PauseReason};
pub use geometry::Rect;
pub use layout::{nearest_zone, Layout, LayoutError, ZoneFrac};
pub use open::{
    can_start, open_items, open_setup, web_page, OpenItem, OpenStep, Opener, Opening, StepState,
    StoredApp,
};
pub use profiles::{pick_workspace, TopologyWatcher};
pub use project::{
    validate_projects, AudioPresets, DesktopAgent, FolderOpener, Integrations, Project,
    ProjectReport, StepResult, TerminalSessions,
};
pub use rescue::{is_offscreen, rescue_offscreen, rescue_target, RescueReport};
pub use safety::DenyList;
pub use saved::{
    capture_places, default_folder, layout_map, safe_name, setup_hotkeys, setup_names, setup_path,
    LayoutMap,
};
pub use smart::{smart_zone, snap_focused, Direction, WindowKind};
pub use snapshot::{capture, History, SavedWindow, Snapshot};
pub use topology::{resolve, Remap, Resolved};
pub use workspace::{Hotkey, MonitorSlot, Rule, Workspace, WorkspaceError};

#[cfg(windows)]
pub use windows::{register_hotkey, HotkeyGuard, WindowsDesktop};
