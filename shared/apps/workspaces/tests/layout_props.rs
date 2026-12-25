//! Property tests with a small seeded generator (no extra dependency).
use workspaces_core::{nearest_zone, Layout, Rect, ZoneFrac};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo + 1) as u64) as i64
    }
}

const DPIS: [u32; 7] = [96, 120, 144, 168, 192, 240, 288];

fn work_area(rng: &mut Rng) -> Rect {
    // Negative origins (monitor left of primary) and portrait (rotated) sizes.
    let (l, t) = (rng.range(-4000, 4000) as i32, rng.range(-2000, 2000) as i32);
    let (w, h) = (rng.range(640, 7680) as i32, rng.range(480, 4320) as i32);
    Rect::new(l, t, l + w, t + h)
}

fn gap_between(a: &Rect, b: &Rect) -> Option<i32> {
    // Horizontal neighbours sharing rows, or vertical neighbours sharing columns.
    if a.top == b.top && a.bottom == b.bottom {
        Some(if a.right <= b.left {
            b.left - a.right
        } else {
            a.left - b.right
        })
    } else if a.left == b.left && a.right == b.right {
        Some(if a.bottom <= b.top {
            b.top - a.bottom
        } else {
            a.top - b.bottom
        })
    } else {
        None
    }
}

#[test]
fn grid_zones_never_overlap_and_neighbours_are_exactly_one_gap_apart() {
    let mut rng = Rng(0x5EED);
    for _ in 0..5000 {
        let work = work_area(&mut rng);
        let dpi = DPIS[rng.range(0, 6) as usize];
        let (columns, rows) = (rng.range(1, 6) as u32, rng.range(1, 6) as u32);
        let gap = rng.range(0, 24) as u32;
        let layout = Layout::Grid { columns, rows, gap };
        let rects = layout.rects(work, dpi).unwrap();
        let gap_px = (f64::from(gap) * f64::from(dpi) / 96.0).round() as i32;
        assert_eq!(rects.len(), (columns * rows) as usize);
        for (i, a) in rects.iter().enumerate() {
            assert!(work.contains(a), "{a:?} outside {work:?}");
            for b in &rects[i + 1..] {
                assert_eq!(a.intersection_area(b), 0, "{a:?} overlaps {b:?}");
                if let Some(g) = gap_between(a, b) {
                    assert!(g >= gap_px, "{a:?} and {b:?} closer than the gap {gap_px}");
                }
            }
            // Right/bottom neighbours in the grid are exactly one gap apart.
            let (x, y) = (i as u32 % columns, i as u32 / columns);
            if x + 1 < columns {
                assert_eq!(rects[i + 1].left - a.right, gap_px);
            }
            if y + 1 < rows {
                assert_eq!(rects[i + columns as usize].top - a.bottom, gap_px);
            }
        }
    }
}

#[test]
fn gapless_grid_covers_the_whole_work_area() {
    let mut rng = Rng(42);
    for _ in 0..5000 {
        let work = work_area(&mut rng);
        let layout = Layout::Grid {
            columns: rng.range(1, 16) as u32,
            rows: rng.range(1, 16) as u32,
            gap: 0,
        };
        let rects = layout.rects(work, DPIS[rng.range(0, 6) as usize]).unwrap();
        let total: i64 = rects.iter().map(Rect::area).sum();
        assert_eq!(total, work.area(), "grid leaves holes in {work:?}");
    }
}

#[test]
fn custom_zones_that_do_not_overlap_stay_apart_after_rounding() {
    let mut rng = Rng(7);
    for _ in 0..3000 {
        let work = work_area(&mut rng);
        // Split the area at a random fraction, both ways.
        let fx = rng.range(10, 90) as f64 / 100.0;
        let fy = rng.range(10, 90) as f64 / 100.0;
        let zones = vec![
            ZoneFrac {
                left: 0.0,
                top: 0.0,
                right: fx,
                bottom: 1.0,
            },
            ZoneFrac {
                left: fx,
                top: 0.0,
                right: 1.0,
                bottom: fy,
            },
            ZoneFrac {
                left: fx,
                top: fy,
                right: 1.0,
                bottom: 1.0,
            },
        ];
        let gap = rng.range(0, 16) as u32;
        let rects = Layout::Custom { zones, gap }.rects(work, 96).unwrap();
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert_eq!(a.intersection_area(b), 0);
            }
        }
        if gap == 0 {
            assert_eq!(rects.iter().map(Rect::area).sum::<i64>(), work.area());
        }
    }
}

#[test]
fn gap_scales_with_dpi() {
    let work = Rect::new(0, 0, 1000, 1000);
    let l = Layout::Grid {
        columns: 2,
        rows: 1,
        gap: 8,
    };
    let at = |dpi| {
        let r = l.rects(work, dpi).unwrap();
        r[1].left - r[0].right
    };
    assert_eq!(at(96), 8);
    assert_eq!(at(144), 12);
    assert_eq!(at(192), 16);
}

#[test]
fn rotated_monitor_splits_along_its_long_side() {
    // A 1080x1920 portrait monitor, two rows.
    let r = Layout::Grid {
        columns: 1,
        rows: 2,
        gap: 0,
    }
    .rects(Rect::new(0, 0, 1080, 1920), 96)
    .unwrap();
    assert_eq!(
        r,
        vec![Rect::new(0, 0, 1080, 960), Rect::new(0, 960, 1080, 1920)]
    );
}

#[test]
fn too_small_and_invalid_layouts_are_errors() {
    assert!(Layout::Grid {
        columns: 16,
        rows: 1,
        gap: 200
    }
    .rects(Rect::new(0, 0, 800, 600), 96)
    .is_err());
    assert!(Layout::Grid {
        columns: 0,
        rows: 1,
        gap: 0
    }
    .validate()
    .is_err());
    assert!(Layout::Grid {
        columns: 17,
        rows: 1,
        gap: 0
    }
    .validate()
    .is_err());
    let bad = ZoneFrac {
        left: 0.5,
        top: 0.0,
        right: 0.5,
        bottom: 1.0,
    };
    assert!(Layout::Custom {
        zones: vec![bad],
        gap: 0
    }
    .validate()
    .is_err());
    let nan = ZoneFrac {
        left: f64::NAN,
        top: 0.0,
        right: 0.5,
        bottom: 1.0,
    };
    assert!(Layout::Custom {
        zones: vec![nan],
        gap: 0
    }
    .validate()
    .is_err());
    assert!(Layout::Custom {
        zones: vec![],
        gap: 0
    }
    .validate()
    .is_err());
}

#[test]
fn snapping_picks_largest_overlap_then_closest_centre() {
    let zones = Layout::Grid {
        columns: 3,
        rows: 1,
        gap: 0,
    }
    .rects(Rect::new(0, 0, 3000, 1000), 96)
    .unwrap();
    assert_eq!(nearest_zone(&zones, &Rect::new(900, 0, 1600, 500)), Some(1));
    assert_eq!(
        nearest_zone(&zones, &Rect::new(5000, 0, 5100, 100)),
        Some(2)
    );
    assert_eq!(
        nearest_zone(&zones, &Rect::new(-500, 0, -400, 100)),
        Some(0)
    );
    assert_eq!(nearest_zone(&[], &Rect::new(0, 0, 1, 1)), None);
}
