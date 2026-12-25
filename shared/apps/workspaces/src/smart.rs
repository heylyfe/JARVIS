//! Smart zones: a hotkey moves the focused window to the neighbouring
//! zone in one direction, and when several zones qualify it picks the one
//! that suits the kind of app (browsers wide, terminals narrow). Drag
//! snapping is not built: it needs a system-wide mouse hook.

use crate::apply::{execute, skip_reason, zone_rects, ApplyError, ApplyReport, Plan, PlannedMove};
use crate::desktop::{Desktop, Window};
use crate::game::game_pause;
use crate::geometry::Rect;
use crate::safety::DenyList;
use crate::workspace::Workspace;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowKind {
    /// Wants the widest zone.
    Browser,
    /// Wants a tall, narrow zone.
    Terminal,
    /// Wants the largest zone.
    Editor,
    /// Chat and media players: happy in the smallest zone.
    Side,
    /// No preference: nearest zone.
    Other,
}

const BROWSERS: &[&str] = &[
    "chrome",
    "msedge",
    "firefox",
    "brave",
    "opera",
    "vivaldi",
    "arc",
    "librewolf",
    "zen",
];
const TERMINALS: &[&str] = &[
    "windowsterminal",
    "wt",
    "powershell",
    "pwsh",
    "cmd",
    "conhost",
    "wezterm-gui",
    "alacritty",
    "mintty",
];
const EDITORS: &[&str] = &[
    "code",
    "code - insiders",
    "devenv",
    "rustrover64",
    "idea64",
    "sublime_text",
    "notepad++",
    "zed",
    "cursor",
];
const SIDE: &[&str] = &[
    "discord", "slack", "teams", "ms-teams", "telegram", "signal", "whatsapp", "spotify", "vlc",
    "mpv",
];

impl WindowKind {
    /// From the executable's file name (without `.exe`), case-insensitive.
    pub fn of(exe: &str) -> Self {
        let file = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_lowercase();
        let stem = file.strip_suffix(".exe").unwrap_or(&file);
        let is = |list: &[&str]| list.contains(&stem);
        if is(BROWSERS) {
            Self::Browser
        } else if is(TERMINALS) {
            Self::Terminal
        } else if is(EDITORS) {
            Self::Editor
        } else if is(SIDE) {
            Self::Side
        } else {
            Self::Other
        }
    }

    /// Higher is better.
    fn score(self, z: &Rect) -> i64 {
        let (w, h) = (i64::from(z.width()), i64::from(z.height()));
        match self {
            Self::Browser => w,
            Self::Editor => w * h,
            Self::Terminal => h * 1000 / w.max(1),
            Self::Side => -(w * h),
            Self::Other => 0,
        }
    }
}

/// Distance from `from` to `to` along `dir`, if `to` lies that way
/// (centre past `from`'s centre). Doubled coordinates stay integers.
fn ahead(from: &Rect, to: &Rect, dir: Direction) -> Option<i64> {
    let ((fx, fy), (tx, ty)) = (from.center2(), to.center2());
    let d = match dir {
        Direction::Left => fx - tx,
        Direction::Right => tx - fx,
        Direction::Up => fy - ty,
        Direction::Down => ty - fy,
    };
    (d > 0).then_some(d)
}

/// Pick the next zone from `window` going `dir`. `zones` is grouped per
/// monitor. The closest monitor that has a zone that way wins; inside it,
/// the zone that suits `kind`, then the nearest. The zone holding the
/// window's centre is never picked. `None` at the edge of the last monitor.
pub fn smart_zone(
    zones: &[Vec<Rect>],
    window: &Rect,
    kind: WindowKind,
    dir: Direction,
) -> Option<Rect> {
    let ahead_all: Vec<(usize, Rect, i64)> = zones
        .iter()
        .enumerate()
        .flat_map(|(m, zs)| zs.iter().map(move |z| (m, *z)))
        // Never the zone the window is already in (holds its centre).
        .filter(|(_, z)| {
            let (cx, cy) = window.center2();
            !(2 * i64::from(z.left) <= cx
                && cx < 2 * i64::from(z.right)
                && 2 * i64::from(z.top) <= cy
                && cy < 2 * i64::from(z.bottom))
        })
        .filter_map(|(m, z)| Some((m, z, ahead(window, &z, dir)?)))
        .collect();
    // Prefer zones in line with the window (sharing rows for left/right,
    // columns for up/down); fall back to anything that way.
    let in_line = |z: &Rect| match dir {
        Direction::Left | Direction::Right => z.top < window.bottom && window.top < z.bottom,
        Direction::Up | Direction::Down => z.left < window.right && window.left < z.right,
    };
    let candidates: Vec<(usize, Rect, i64)> = if ahead_all.iter().any(|(_, z, _)| in_line(z)) {
        ahead_all
            .into_iter()
            .filter(|(_, z, _)| in_line(z))
            .collect()
    } else {
        ahead_all
    };
    let nearest_monitor = candidates.iter().min_by_key(|(_, _, d)| *d)?.0;
    // Ties go to the earlier zone (top-left first) so the result is stable.
    candidates
        .into_iter()
        .enumerate()
        .filter(|(_, (m, ..))| *m == nearest_monitor)
        .max_by_key(|(i, (_, z, d))| {
            (
                kind.score(z),
                -d,
                -z.center_distance2(window),
                std::cmp::Reverse(*i),
            )
        })
        .map(|(_, (_, z, _))| z)
}

/// Move the focused window one zone `dir` using `ws`'s layouts, verified,
/// with an undo snapshot. Paused while a game runs; empty when nothing is
/// focused, the window must be skipped, or there is no zone that way.
pub fn snap_focused(
    ws: &Workspace,
    desk: &mut dyn Desktop,
    deny: &DenyList,
    dir: Direction,
) -> Result<ApplyReport, ApplyError> {
    let empty = |paused| ApplyReport {
        paused,
        ..Default::default()
    };
    if let Some(p) = game_pause(&*desk, deny)? {
        return Ok(empty(Some(p)));
    }
    let Some(id) = desk.foreground() else {
        return Ok(empty(None));
    };
    let Some(w): Option<Window> = desk.windows()?.into_iter().find(|w| w.id == id) else {
        return Ok(empty(None));
    };
    let monitors = desk.monitors()?;
    let (zones, remaps) = zone_rects(ws, &monitors)?;
    let target = match skip_reason(&w, deny) {
        Some(s) => Err(s),
        None => match smart_zone(&zones, &w.frame, WindowKind::of(&w.exe), dir) {
            Some(z) => Ok(z),
            None => return Ok(empty(None)),
        },
    };
    let mv = PlannedMove {
        id,
        exe: w.exe,
        title: w.title,
        rule: 0,
        target,
    };
    Ok(execute(
        Plan {
            paused: None,
            remaps,
            moves: vec![mv],
            monitors,
        },
        desk,
    ))
}
