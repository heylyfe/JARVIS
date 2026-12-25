use crate::desktop::Monitor;
use crate::workspace::Workspace;

/// Pick the workspace to auto-apply for the connected monitors. Only
/// workspaces with `auto_apply = true` count. An exact match of device
/// paths wins; otherwise the one with most of its monitors present, then
/// fewest missing, then file order. `None` when none has any monitor
/// present.
pub fn pick_workspace<'a>(all: &'a [Workspace], monitors: &[Monitor]) -> Option<&'a Workspace> {
    let connected: Vec<String> = monitors
        .iter()
        .map(|m| m.device_path.to_lowercase())
        .collect();
    all.iter()
        .enumerate()
        .filter(|(_, ws)| ws.auto_apply)
        .filter_map(|(i, ws)| {
            let present = ws
                .monitors
                .iter()
                .filter(|s| connected.contains(&s.device_path.to_lowercase()))
                .count();
            let missing = ws.monitors.len() - present;
            let exact = missing == 0 && present == connected.len();
            (present > 0).then_some((
                (
                    exact,
                    present,
                    std::cmp::Reverse(missing),
                    std::cmp::Reverse(i),
                ),
                ws,
            ))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, ws)| ws)
}

/// Debounces monitor changes. Docking fires several WM_DISPLAYCHANGE
/// messages in a row; act only once the set of monitors has been stable
/// for `settle_ms`. Feed it on every display-change message and on a timer
/// tick; it never polls by itself.
#[derive(Clone, Debug)]
pub struct TopologyWatcher {
    settle_ms: u64,
    current: Vec<String>,
    pending: Option<(Vec<String>, u64)>,
}

impl TopologyWatcher {
    /// `initial` is the monitors at start-up, which do not count as a change.
    pub fn new(initial: &[Monitor], settle_ms: u64) -> Self {
        Self {
            settle_ms,
            current: key(initial),
            pending: None,
        }
    }

    /// Returns true exactly once per settled change.
    pub fn observe(&mut self, monitors: &[Monitor], now_ms: u64) -> bool {
        let k = key(monitors);
        if k == self.current {
            self.pending = None;
            return false;
        }
        match &self.pending {
            Some((p, since)) if *p == k => {
                if now_ms.saturating_sub(*since) >= self.settle_ms {
                    self.current = k;
                    self.pending = None;
                    return true;
                }
            }
            _ => self.pending = Some((k, now_ms)),
        }
        false
    }

    /// When to call [`Self::observe`] again, if a change is waiting.
    pub fn next_check_ms(&self) -> Option<u64> {
        self.pending
            .as_ref()
            .map(|(_, since)| since + self.settle_ms)
    }
}

fn key(monitors: &[Monitor]) -> Vec<String> {
    let mut v: Vec<String> = monitors
        .iter()
        .map(|m| m.device_path.to_lowercase())
        .collect();
    v.sort();
    v.dedup();
    v
}
