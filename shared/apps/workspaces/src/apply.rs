use crate::desktop::{Desktop, DesktopError, Monitor, MoveError, WindowId};
use crate::game::{game_pause, PauseReason};
use crate::geometry::Rect;
use crate::layout::LayoutError;
use crate::safety::DenyList;
use crate::snapshot::Snapshot;
use crate::topology::{resolve, Remap};
use crate::workspace::Workspace;

/// How far (per edge, physical pixels) a window may land from its zone and
/// still count as placed. Covers rounding in apps that snap to a grid.
pub const TOLERANCE_PX: i32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// On the shipped deny list (anti-cheat, launcher, game folder).
    DenyList,
    Fullscreen,
    /// Elevated window; UIPI would refuse the move.
    Elevated,
    /// Windows reports the app as hung; moving it could block us.
    NotResponding,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Re-read frame matches the target.
    Placed {
        frame: Rect,
    },
    /// The move ran but the window is somewhere else (minimum size, the app
    /// moved itself, the monitor went away).
    Elsewhere {
        wanted: Rect,
        actual: Rect,
    },
    Skipped(SkipReason),
    /// Windows said no (access denied).
    Refused,
    WindowClosed,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowResult {
    pub id: WindowId,
    pub exe: String,
    pub title: String,
    /// Index of the matching rule (0 for rescue and undo).
    pub rule: usize,
    pub outcome: Outcome,
}

/// What apply would do, without moving anything. Automation shows this as
/// its dry run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Game-safe mode: set, and nothing else filled in, while a game runs.
    pub paused: Option<PauseReason>,
    pub remaps: Vec<Remap>,
    pub moves: Vec<PlannedMove>,
    /// Monitors seen while planning, to spot changes during apply.
    pub monitors: Vec<Monitor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedMove {
    pub id: WindowId,
    pub exe: String,
    pub title: String,
    pub rule: usize,
    /// Target frame, or why the window will be left alone.
    pub target: Result<Rect, SkipReason>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    /// Nothing was moved because a game is running (game-safe mode).
    pub paused: Option<PauseReason>,
    pub remaps: Vec<Remap>,
    /// Only windows that matched a rule. Others are never touched.
    pub windows: Vec<WindowResult>,
    /// Monitors were added or removed while applying; apply again.
    pub topology_changed: bool,
    /// Where the moved windows were before; pass to [`Snapshot::restore`].
    pub undo: Snapshot,
}

impl ApplyReport {
    pub fn all_placed(&self) -> bool {
        self.paused.is_none()
            && self
                .windows
                .iter()
                .all(|w| matches!(w.outcome, Outcome::Placed { .. }))
    }
}

#[derive(Debug)]
pub enum ApplyError {
    Desktop(DesktopError),
    NoMonitors,
    Layout { slot: String, error: LayoutError },
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Desktop(e) => e.fmt(f),
            Self::NoMonitors => write!(f, "no monitor is connected"),
            Self::Layout { slot, error } => write!(f, "monitor {slot:?}: {error}"),
        }
    }
}
impl std::error::Error for ApplyError {}
impl From<DesktopError> for ApplyError {
    fn from(e: DesktopError) -> Self {
        Self::Desktop(e)
    }
}

/// Why a window must not be touched, if any.
pub(crate) fn skip_reason(w: &crate::Window, deny: &DenyList) -> Option<SkipReason> {
    if deny.denies(&w.exe) {
        Some(SkipReason::DenyList)
    } else if w.fullscreen {
        Some(SkipReason::Fullscreen)
    } else if w.elevated {
        Some(SkipReason::Elevated)
    } else if !w.responding {
        Some(SkipReason::NotResponding)
    } else {
        None
    }
}

/// Work out every move without touching a window.
pub fn plan(ws: &Workspace, desk: &dyn Desktop, deny: &DenyList) -> Result<Plan, ApplyError> {
    if let Some(p) = game_pause(desk, deny)? {
        return Ok(Plan {
            paused: Some(p),
            ..Default::default()
        });
    }
    let monitors = desk.monitors()?;
    let (zones, remaps) = zone_rects(ws, &monitors)?;
    let mut moves = Vec::new();
    let windows = desk.windows()?;
    let rules = ws.assign(&windows);
    for (w, rule) in windows.into_iter().zip(rules) {
        let Some(rule) = rule else {
            continue;
        };
        let r = &ws.rules[rule];
        let slot = ws
            .monitors
            .iter()
            .position(|m| m.id == r.monitor)
            .expect("validated");
        let target = match skip_reason(&w, deny) {
            Some(s) => Err(s),
            None => Ok(zones[slot][r.zone]),
        };
        moves.push(PlannedMove {
            id: w.id,
            exe: w.exe,
            title: w.title,
            rule,
            target,
        });
    }
    Ok(Plan {
        paused: None,
        remaps,
        moves,
        monitors,
    })
}

/// Carry out a plan, re-reading every window afterwards.
pub fn execute(plan: Plan, desk: &mut dyn Desktop) -> ApplyReport {
    let mut report = ApplyReport {
        paused: plan.paused,
        remaps: plan.remaps,
        ..Default::default()
    };
    if report.paused.is_some() {
        return report;
    }
    let ids: Vec<WindowId> = plan
        .moves
        .iter()
        .filter(|m| m.target.is_ok())
        .map(|m| m.id)
        .collect();
    report.undo = Snapshot::take(&*desk, &ids);
    for m in plan.moves {
        let outcome = match m.target {
            Err(s) => Outcome::Skipped(s),
            Ok(target) => place(desk, m.id, target),
        };
        report.windows.push(WindowResult {
            id: m.id,
            exe: m.exe,
            title: m.title,
            rule: m.rule,
            outcome,
        });
    }
    report.topology_changed = desk
        .monitors()
        .map(|now| !same_monitors(&now, &plan.monitors))
        .unwrap_or(true);
    report
}

/// Move every window that matches a rule into its zone, then re-read where
/// it really is. Call only on explicit user action (or an opted-in
/// monitor change, see [`crate::pick_workspace`]).
pub fn apply(
    ws: &Workspace,
    desk: &mut dyn Desktop,
    deny: &DenyList,
) -> Result<ApplyReport, ApplyError> {
    let p = plan(ws, &*desk, deny)?;
    Ok(execute(p, desk))
}

pub(crate) fn same_monitors(a: &[Monitor], b: &[Monitor]) -> bool {
    let key = |ms: &[Monitor]| {
        let mut v: Vec<String> = ms.iter().map(|m| m.device_path.to_lowercase()).collect();
        v.sort();
        v
    };
    key(a) == key(b)
}

/// Move, re-read, and try once more if it missed: a window crossing to a
/// monitor with another DPI rescales itself after the first move.
pub(crate) fn place(desk: &mut dyn Desktop, id: WindowId, target: Rect) -> Outcome {
    let mut actual = target;
    for _ in 0..2 {
        if let Err(e) = desk.move_window(id, target) {
            return move_failed(e);
        }
        actual = match desk.frame(id) {
            Ok(r) => r,
            Err(e) => return move_failed(e),
        };
        if actual.close_to(&target, TOLERANCE_PX) {
            return Outcome::Placed { frame: actual };
        }
    }
    Outcome::Elsewhere {
        wanted: target,
        actual,
    }
}

pub(crate) fn move_failed(e: MoveError) -> Outcome {
    match e {
        MoveError::Gone => Outcome::WindowClosed,
        MoveError::AccessDenied => Outcome::Refused,
        MoveError::Other(m) => Outcome::Failed(m),
    }
}

/// Zone rectangles per workspace slot, on the monitor each slot resolves
/// to, plus the slots that had to move to a stand-in monitor.
pub fn zone_rects(
    ws: &Workspace,
    monitors: &[Monitor],
) -> Result<(Vec<Vec<Rect>>, Vec<Remap>), ApplyError> {
    let resolved = resolve(ws, monitors).ok_or(ApplyError::NoMonitors)?;
    let zones = ws
        .monitors
        .iter()
        .zip(&resolved.targets)
        .map(|(slot, m)| {
            slot.layout
                .rects(m.work_area, m.dpi)
                .map_err(|error| ApplyError::Layout {
                    slot: slot.id.clone(),
                    error,
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((zones, resolved.remaps))
}
