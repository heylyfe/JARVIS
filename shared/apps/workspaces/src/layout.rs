use crate::geometry::Rect;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Largest grid side and gap accepted from a config file.
pub const MAX_GRID: u32 = 16;
pub const MAX_GAP: u32 = 200;

/// A zone as fractions (0.0..=1.0) of a monitor's work area. Edges, not
/// sizes, so two zones that share an edge round to the same pixel.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoneFrac {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// `gap` is in logical pixels (96 DPI) and is scaled per monitor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Layout {
    Grid {
        columns: u32,
        rows: u32,
        #[serde(default)]
        gap: u32,
    },
    Custom {
        zones: Vec<ZoneFrac>,
        #[serde(default)]
        gap: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutError {
    GridSize {
        columns: u32,
        rows: u32,
    },
    GapTooLarge(u32),
    NoZones,
    BadZone {
        index: usize,
        zone: ZoneFrac,
    },
    /// The work area is too small for this layout at this gap and DPI.
    ZoneTooSmall {
        index: usize,
    },
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GridSize { columns, rows } => {
                write!(
                    f,
                    "grid {columns}x{rows} is invalid (each side 1..={MAX_GRID})"
                )
            }
            Self::GapTooLarge(g) => write!(f, "gap {g} is larger than {MAX_GAP}"),
            Self::NoZones => write!(f, "custom layout has no zones"),
            Self::BadZone { index, zone } => write!(
                f,
                "zone {index} {zone:?} must have 0 <= left < right <= 1 and 0 <= top < bottom <= 1"
            ),
            Self::ZoneTooSmall { index } => {
                write!(
                    f,
                    "zone {index} has no room left after the gap on this monitor"
                )
            }
        }
    }
}
impl std::error::Error for LayoutError {}

impl Layout {
    pub fn gap(&self) -> u32 {
        match self {
            Self::Grid { gap, .. } | Self::Custom { gap, .. } => *gap,
        }
    }

    pub fn validate(&self) -> Result<(), LayoutError> {
        if self.gap() > MAX_GAP {
            return Err(LayoutError::GapTooLarge(self.gap()));
        }
        match self {
            Self::Grid { columns, rows, .. } => {
                if !(1..=MAX_GRID).contains(columns) || !(1..=MAX_GRID).contains(rows) {
                    return Err(LayoutError::GridSize {
                        columns: *columns,
                        rows: *rows,
                    });
                }
            }
            Self::Custom { zones, .. } => {
                if zones.is_empty() {
                    return Err(LayoutError::NoZones);
                }
                for (index, z) in zones.iter().enumerate() {
                    let ok = |a: f64, b: f64| {
                        (0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b) && a < b
                    };
                    if !ok(z.left, z.right) || !ok(z.top, z.bottom) {
                        return Err(LayoutError::BadZone { index, zone: *z });
                    }
                }
            }
        }
        Ok(())
    }

    pub fn zone_count(&self) -> usize {
        match self {
            Self::Grid { columns, rows, .. } => (*columns * *rows) as usize,
            Self::Custom { zones, .. } => zones.len(),
        }
    }

    /// Zones in reading order (row by row for grids).
    pub fn zones(&self) -> Vec<ZoneFrac> {
        match self {
            Self::Grid { columns, rows, .. } => {
                let (c, r) = (f64::from(*columns), f64::from(*rows));
                let mut out = Vec::with_capacity(self.zone_count());
                for y in 0..*rows {
                    for x in 0..*columns {
                        out.push(ZoneFrac {
                            left: f64::from(x) / c,
                            top: f64::from(y) / r,
                            right: f64::from(x + 1) / c,
                            bottom: f64::from(y + 1) / r,
                        });
                    }
                }
                out
            }
            Self::Custom { zones, .. } => zones.clone(),
        }
    }

    /// Zone rectangles in physical pixels for one monitor.
    ///
    /// Edges are rounded first, then each zone is inset by half the gap on
    /// every side, so neighbours are exactly `gap` apart and the outer margin
    /// is half a gap. `dpi` is the monitor's effective DPI (96 = 100 %).
    pub fn rects(&self, work: Rect, dpi: u32) -> Result<Vec<Rect>, LayoutError> {
        self.validate()?;
        let gap = (f64::from(self.gap()) * f64::from(dpi.max(1)) / 96.0).round() as i32;
        let (lo, hi) = (gap / 2, gap - gap / 2);
        let (w, h) = (f64::from(work.width()), f64::from(work.height()));
        let x = |f: f64| work.left + (f * w).round() as i32;
        let y = |f: f64| work.top + (f * h).round() as i32;
        self.zones()
            .iter()
            .enumerate()
            .map(|(index, z)| {
                let r = Rect::new(
                    x(z.left) + lo,
                    y(z.top) + lo,
                    x(z.right) - hi,
                    y(z.bottom) - hi,
                );
                if r.width() > 0 && r.height() > 0 {
                    Ok(r)
                } else {
                    Err(LayoutError::ZoneTooSmall { index })
                }
            })
            .collect()
    }
}

/// The zone that overlaps `window` most; when none overlaps, the zone whose
/// centre is closest. `None` only for an empty list.
pub fn nearest_zone(zones: &[Rect], window: &Rect) -> Option<usize> {
    // Ties go to the lowest index so the result is stable.
    let best = (0..zones.len())
        .max_by_key(|&i| (zones[i].intersection_area(window), std::cmp::Reverse(i)))?;
    if zones[best].intersection_area(window) > 0 {
        return Some(best);
    }
    (0..zones.len()).min_by_key(|&i| zones[i].center_distance2(window))
}
