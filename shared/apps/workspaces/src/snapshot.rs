use crate::apply::{move_failed, place, skip_reason, Outcome, WindowResult};
use crate::desktop::{Desktop, DesktopError, Monitor, WindowId, WindowState};
use crate::game::{game_pause, PauseReason};
use crate::geometry::Rect;
use crate::layout::{nearest_zone, Layout};
use crate::safety::DenyList;
use crate::workspace::{MonitorSlot, Rule, Workspace};
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedWindow {
    pub id: WindowId,
    pub frame: Rect,
    pub state: WindowState,
}

/// Where some windows were at one moment. In memory only: window handles
/// do not survive a restart. To keep an arrangement, use [`capture`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub windows: Vec<SavedWindow>,
}

impl Snapshot {
    /// Record these windows now. Windows that already closed are left out.
    pub fn take(desk: &dyn Desktop, ids: &[WindowId]) -> Self {
        let windows = ids
            .iter()
            .filter_map(|&id| {
                Some(SavedWindow {
                    id,
                    frame: desk.frame(id).ok()?,
                    state: desk.state(id).ok()?,
                })
            })
            .collect();
        Self { windows }
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// Put every window back (frame, then maximised/minimised state) and
    /// report what really happened.
    pub fn restore(&self, desk: &mut dyn Desktop) -> Vec<WindowResult> {
        self.windows
            .iter()
            .map(|s| {
                let mut outcome = place(desk, s.id, s.frame);
                if s.state != WindowState::Normal
                    && matches!(outcome, Outcome::Placed { .. } | Outcome::Elsewhere { .. })
                {
                    outcome = match desk.set_state(s.id, s.state).and_then(|_| desk.state(s.id)) {
                        Ok(now) if now == s.state => outcome,
                        Ok(now) => {
                            Outcome::Failed(format!("state is {now:?}, wanted {:?}", s.state))
                        }
                        Err(e) => move_failed(e),
                    };
                }
                WindowResult {
                    id: s.id,
                    exe: String::new(),
                    title: String::new(),
                    rule: 0,
                    outcome,
                }
            })
            .collect()
    }
}

/// Bounded undo stack of snapshots taken before each apply.
#[derive(Clone, Debug)]
pub struct History {
    stack: VecDeque<Snapshot>,
    cap: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::new(10)
    }
}

impl History {
    pub fn new(cap: usize) -> Self {
        Self {
            stack: VecDeque::new(),
            cap: cap.max(1),
        }
    }
    /// Empty snapshots are ignored, so a no-op apply leaves undo alone.
    pub fn push(&mut self, s: Snapshot) {
        if s.is_empty() {
            return;
        }
        if self.stack.len() == self.cap {
            self.stack.pop_front();
        }
        self.stack.push_back(s);
    }
    pub fn len(&self) -> usize {
        self.stack.len()
    }
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }
    /// Restore the newest snapshot. `Ok(None)` when there is nothing to
    /// undo; `Err` while a game runs (the snapshot stays for later).
    pub fn undo(
        &mut self,
        desk: &mut dyn Desktop,
        deny: &DenyList,
    ) -> Result<Option<Vec<WindowResult>>, PauseReason> {
        if let Ok(Some(p)) = game_pause(&*desk, deny) {
            return Err(p);
        }
        Ok(self.stack.pop_back().map(|s| s.restore(desk)))
    }
}

/// Save the current arrangement as a workspace: one slot per connected
/// monitor with `layout_for(monitor)`, and one rule per window pointing at
/// the zone it overlaps most. Titles are kept only for apps with several
/// windows, to tell those apart. Skipped windows (deny
/// list, fullscreen, elevated, hung, minimised, unknown exe) get no rule.
pub fn capture(
    desk: &dyn Desktop,
    name: &str,
    layout_for: &dyn Fn(&Monitor) -> Layout,
    deny: &DenyList,
) -> Result<Workspace, DesktopError> {
    let monitors = desk.monitors()?;
    let mut ws = Workspace {
        name: name.into(),
        hotkey: None,
        auto_apply: false,
        monitors: Vec::new(),
        rules: Vec::new(),
    };
    let mut zones = Vec::new();
    for (i, m) in monitors.iter().enumerate() {
        let layout = layout_for(m);
        zones.push(layout.rects(m.work_area, m.dpi).unwrap_or_default());
        ws.monitors.push(MonitorSlot {
            id: format!("m{}", i + 1),
            device_path: m.device_path.clone(),
            last_work_area: Some(m.work_area),
            layout,
        });
    }
    for w in desk.windows()? {
        if w.exe.is_empty() || w.state == WindowState::Minimized || skip_reason(&w, deny).is_some()
        {
            continue;
        }
        let Some(mi) =
            (0..monitors.len()).max_by_key(|&i| monitors[i].bounds.intersection_area(&w.frame))
        else {
            continue;
        };
        let Some(zone) = nearest_zone(&zones[mi], &w.frame) else {
            continue;
        };
        ws.rules.push(Rule {
            exe: w.exe,
            class: lasting_class(&w.class).then_some(w.class),
            title: None,
            last_title: Some(w.title),
            app_id: w.app_id,
            monitor: ws.monitors[mi].id.clone(),
            zone,
        });
    }
    let alone: Vec<bool> = ws
        .rules
        .iter()
        .map(|a| ws.rules.iter().filter(|b| a.same_app(b)).count() == 1)
        .collect();
    for (rule, alone) in ws.rules.iter_mut().zip(alone) {
        if alone {
            rule.last_title = None;
        }
    }
    Ok(ws)
}

/// Whether a window class says the same after the app starts again. WPF and
/// Windows Forms put a new code in it every time.
fn lasting_class(class: &str) -> bool {
    let new_each_time = ["HwndWrapper[", "WindowsForms"];
    !class.is_empty() && !new_each_time.iter().any(|start| class.starts_with(start))
}
