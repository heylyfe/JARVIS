use serde::{Deserialize, Serialize};

/// A rectangle in physical pixels, Win32 `RECT` style (right/bottom exclusive).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn area(&self) -> i64 {
        i64::from(self.width().max(0)) * i64::from(self.height().max(0))
    }
    pub fn intersection_area(&self, other: &Rect) -> i64 {
        Rect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        )
        .area_if_valid()
    }
    fn area_if_valid(&self) -> i64 {
        if self.width() > 0 && self.height() > 0 {
            self.area()
        } else {
            0
        }
    }
    pub fn contains(&self, inner: &Rect) -> bool {
        inner.left >= self.left
            && inner.top >= self.top
            && inner.right <= self.right
            && inner.bottom <= self.bottom
    }
    /// Twice the centre, so it stays an integer.
    pub fn center2(&self) -> (i64, i64) {
        (
            i64::from(self.left) + i64::from(self.right),
            i64::from(self.top) + i64::from(self.bottom),
        )
    }
    pub fn center_distance2(&self, other: &Rect) -> i64 {
        let (ax, ay) = self.center2();
        let (bx, by) = other.center2();
        (ax - bx).pow(2) + (ay - by).pow(2)
    }
    /// Every edge within `tol` pixels.
    pub fn close_to(&self, other: &Rect, tol: i32) -> bool {
        (self.left - other.left).abs() <= tol
            && (self.top - other.top).abs() <= tol
            && (self.right - other.right).abs() <= tol
            && (self.bottom - other.bottom).abs() <= tol
    }
}
