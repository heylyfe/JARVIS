use crate::desktop::Monitor;
use crate::workspace::Workspace;

/// A monitor slot that was missing and was mapped to a stand-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remap {
    pub slot: String,
    pub wanted: String,
    pub used: String,
}

/// Which connected monitor each workspace slot lands on.
#[derive(Clone, Debug)]
pub struct Resolved<'a> {
    /// Same order as `Workspace::monitors`.
    pub targets: Vec<&'a Monitor>,
    pub remaps: Vec<Remap>,
}

/// Match slots to monitors by device path. A missing monitor maps to the
/// connected one closest to where it was last seen (or the primary when
/// that is unknown). Nothing is stored: when the monitor comes back, the
/// next apply puts its windows back on it. `None` when no monitor is
/// connected.
pub fn resolve<'a>(ws: &Workspace, monitors: &'a [Monitor]) -> Option<Resolved<'a>> {
    let fallback = monitors.iter().find(|m| m.primary).or(monitors.first())?;
    let mut out = Resolved {
        targets: Vec::new(),
        remaps: Vec::new(),
    };
    for slot in &ws.monitors {
        let exact = monitors
            .iter()
            .find(|m| m.device_path.eq_ignore_ascii_case(&slot.device_path));
        let target = exact.unwrap_or_else(|| {
            let m = slot
                .last_work_area
                .and_then(|last| {
                    monitors
                        .iter()
                        .min_by_key(|m| m.work_area.center_distance2(&last))
                })
                .unwrap_or(fallback);
            out.remaps.push(Remap {
                slot: slot.id.clone(),
                wanted: slot.device_path.clone(),
                used: m.device_path.clone(),
            });
            m
        });
        out.targets.push(target);
    }
    Some(out)
}
