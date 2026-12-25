//! Layout-preview animation, as a model only: frames of rectangles that a
//! renderer draws with solid fills (no glass, no blur, no art assets).
//! Spec: docs/workspaces/ANIMATION.md.
//!
//! The idea ("shoji"): each new zone slides open from its left edge like a
//! paper sliding door, one after another, while windows glide to their
//! zones. Timing comes from the design tokens: 200 ms (`motion.normal`),
//! at most 24 fps (`decorativeAnimationMaxFps`), easing
//! cubic-bezier(0.2, 0, 0, 1) (`motion.easing.standard`). Reduced motion
//! gives one final frame.

use crate::apply::Plan;
use crate::desktop::{Desktop, WindowId};
use crate::geometry::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionSpec {
    pub duration_ms: u32,
    pub max_fps: u32,
    /// Delay between one zone starting to open and the next.
    pub stagger_ms: u32,
    /// Windows "Show animations" off, or the LyfeOS reduced-motion theme.
    pub reduced_motion: bool,
}

impl Default for MotionSpec {
    fn default() -> Self {
        Self {
            duration_ms: 200,
            max_fps: 24,
            stagger_ms: 30,
            reduced_motion: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewFrame {
    pub t_ms: u32,
    /// Zone outlines, in zone order. A zone still closed has zero width.
    pub zones: Vec<Rect>,
    /// Ghost rectangle of each moving window.
    pub windows: Vec<(WindowId, Rect)>,
}

/// cubic-bezier(0.2, 0, 0, 1) at time `t` (0..=1).
pub fn ease_standard(t: f64) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    // x(s) is strictly increasing for these control points, so bisect.
    let x = |s: f64| 0.6 * s * (1.0 - s) * (1.0 - s) + s * s * s;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if x(mid) < t {
            lo = mid
        } else {
            hi = mid
        }
    }
    let s = (lo + hi) / 2.0;
    3.0 * (1.0 - s) * s * s + s * s * s
}

fn lerp(a: i32, b: i32, p: f64) -> i32 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * p).round() as i32
}

fn lerp_rect(a: &Rect, b: &Rect, p: f64) -> Rect {
    Rect::new(
        lerp(a.left, b.left, p),
        lerp(a.top, b.top, p),
        lerp(a.right, b.right, p),
        lerp(a.bottom, b.bottom, p),
    )
}

/// Frames for switching to `zones` while windows move `from -> to`.
/// Frame times are evenly spaced, never closer than `1000 / max_fps` ms;
/// the first is at 0 and the last at `duration_ms` (fully open, windows
/// at their targets).
pub fn layout_preview(
    zones: &[Rect],
    moves: &[(WindowId, Rect, Rect)],
    spec: &MotionSpec,
) -> Vec<PreviewFrame> {
    let done = |t_ms| PreviewFrame {
        t_ms,
        zones: zones.to_vec(),
        windows: moves.iter().map(|(id, _, to)| (*id, *to)).collect(),
    };
    if spec.reduced_motion || spec.duration_ms == 0 || spec.max_fps == 0 {
        return vec![done(0)];
    }
    let dur = spec.duration_ms;
    let steps = (u64::from(dur) * u64::from(spec.max_fps) / 1000) as u32;
    if steps == 0 {
        return vec![done(0)]; // shorter than one frame: just show the result
    }
    // Every zone gets at least half the duration to open.
    let stagger = if zones.len() > 1 {
        spec.stagger_ms.min(dur / 2 / (zones.len() as u32 - 1))
    } else {
        0
    };
    let open_for = f64::from(dur - stagger * zones.len().saturating_sub(1) as u32);
    (0..=steps)
        .map(|k| {
            let t_ms = (u64::from(dur) * u64::from(k) / u64::from(steps)) as u32;
            if k == steps {
                return done(t_ms);
            }
            let zones = zones
                .iter()
                .enumerate()
                .map(|(i, z)| {
                    let start = f64::from(stagger * i as u32);
                    let p = ease_standard((f64::from(t_ms) - start) / open_for);
                    Rect::new(
                        z.left,
                        z.top,
                        z.left + (f64::from(z.width()) * p).round() as i32,
                        z.bottom,
                    )
                })
                .collect();
            let p = ease_standard(f64::from(t_ms) / f64::from(dur));
            let windows = moves
                .iter()
                .map(|(id, from, to)| (*id, lerp_rect(from, to, p)))
                .collect();
            PreviewFrame {
                t_ms,
                zones,
                windows,
            }
        })
        .collect()
}

/// `(window, from, to)` for every planned move, reading where each window
/// is now. Windows that closed since planning are left out.
pub fn plan_motion(plan: &Plan, desk: &dyn Desktop) -> Vec<(WindowId, Rect, Rect)> {
    plan.moves
        .iter()
        .filter_map(|m| Some((m.id, desk.frame(m.id).ok()?, *m.target.as_ref().ok()?)))
        .collect()
}
