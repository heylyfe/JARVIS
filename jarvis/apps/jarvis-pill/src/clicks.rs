//! Button press state for the pill overlay, without Win32.
//!
//! A press counts only when the mouse goes down and up on the same button
//! identity. A new button at the same place (for example Stop changing to
//! Resume) cancels a press that is under way.

/// Tracks which button the mouse went down on and which one was pressed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ButtonPresses {
    rects: Vec<[i32; 4]>,
    keys: Vec<String>,
    down: Option<usize>,
    pressed: Option<usize>,
}

impl ButtonPresses {
    /// Replaces the buttons shown now. The same rectangles and keys keep a
    /// press that is under way; any change cancels it.
    pub fn set_buttons(&mut self, rects: &[[i32; 4]], keys: &[String]) {
        let keys: Vec<String> = (0..rects.len())
            .map(|index| keys.get(index).cloned().unwrap_or_default())
            .collect();
        if self.rects == rects && self.keys == keys {
            return;
        }
        self.rects = rects.to_vec();
        self.keys = keys;
        self.down = None;
        self.pressed = None;
    }

    pub fn clear(&mut self) {
        self.set_buttons(&[], &[]);
        self.down = None;
        self.pressed = None;
    }

    /// The button at this point, in the window's own pixels.
    pub fn button_at(&self, x: i32, y: i32) -> Option<usize> {
        self.rects.iter().position(|[left, top, right, bottom]| {
            (*left..*right).contains(&x) && (*top..*bottom).contains(&y)
        })
    }

    pub fn mouse_down(&mut self, x: i32, y: i32, own_input: bool) {
        self.down = if own_input { None } else { self.button_at(x, y) };
    }

    pub fn mouse_up(&mut self, x: i32, y: i32, own_input: bool) {
        let button = if own_input { None } else { self.button_at(x, y) };
        if let Some(down) = self.down.take() {
            if Some(down) == button {
                self.pressed = Some(down);
            }
        }
    }

    /// The button that was pressed since the last call, counted from 0.
    pub fn take_pressed(&mut self) -> Option<usize> {
        self.pressed.take()
    }
}
