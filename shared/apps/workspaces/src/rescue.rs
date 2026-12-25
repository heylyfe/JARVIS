use crate::apply::{place, skip_reason, Outcome, WindowResult};
use crate::desktop::{Desktop, DesktopError, Monitor, Window, WindowState};
use crate::game::{game_pause, PauseReason};
use crate::geometry::Rect;
use crate::safety::DenyList;

/// Height of the strip at the top of a window that must be on screen for
/// the user to grab it (title bar), in logical pixels.
const GRAB_STRIP: i32 = 32;
/// Minimum visible width of that strip, logical pixels.
const GRAB_WIDTH: i32 = 64;

/// True when the window's title strip is not reachable on any monitor
/// (after an unplug, a resolution change or an app restoring stale
/// coordinates). Minimised windows are never off-screen.
pub fn is_offscreen(w: &Window, monitors: &[Monitor]) -> bool {
    if w.state == WindowState::Minimized {
        return false;
    }
    let f = w.frame;
    !monitors.iter().any(|m| {
        let scale = |v: i32| (i64::from(v) * i64::from(m.dpi.max(1)) / 96) as i32;
        let strip = Rect::new(
            f.left,
            f.top,
            f.right,
            f.top + scale(GRAB_STRIP).min(f.height().max(1)),
        );
        let visible = Rect::new(
            strip.left.max(m.work_area.left),
            strip.top.max(m.work_area.top),
            strip.right.min(m.work_area.right),
            strip.bottom.min(m.work_area.bottom),
        );
        visible.width() >= scale(GRAB_WIDTH).min(f.width().max(1)) && visible.height() > 0
    })
}

/// Where a rescued window goes: centred on the primary work area, shrunk
/// to fit when larger.
pub fn rescue_target(frame: Rect, home: Rect) -> Rect {
    let (w, h) = (
        frame.width().clamp(1, home.width()),
        frame.height().clamp(1, home.height()),
    );
    let (l, t) = (
        home.left + (home.width() - w) / 2,
        home.top + (home.height() - h) / 2,
    );
    Rect::new(l, t, l + w, t + h)
}

/// Bring every off-screen window back to the primary monitor, verified.
/// The same safety skips as apply: games, anti-cheat, elevated, hung.
/// While a game runs, nothing is touched and `paused` says why.
pub fn rescue_offscreen(
    desk: &mut dyn Desktop,
    deny: &DenyList,
) -> Result<RescueReport, DesktopError> {
    if let Some(p) = game_pause(&*desk, deny)? {
        return Ok(RescueReport {
            paused: Some(p),
            windows: Vec::new(),
        });
    }
    let monitors = desk.monitors()?;
    let Some(home) = monitors
        .iter()
        .find(|m| m.primary)
        .or(monitors.first())
        .map(|m| m.work_area)
    else {
        return Ok(RescueReport::default());
    };
    let mut out = Vec::new();
    for w in desk.windows()? {
        if !is_offscreen(&w, &monitors) {
            continue;
        }
        let outcome = match skip_reason(&w, deny) {
            Some(s) => Outcome::Skipped(s),
            None => place(desk, w.id, rescue_target(w.frame, home)),
        };
        out.push(WindowResult {
            id: w.id,
            exe: w.exe,
            title: w.title,
            rule: 0,
            outcome,
        });
    }
    Ok(RescueReport {
        paused: None,
        windows: out,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RescueReport {
    /// Game-safe mode: nothing was checked or moved.
    pub paused: Option<PauseReason>,
    pub windows: Vec<WindowResult>,
}
