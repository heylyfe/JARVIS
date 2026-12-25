//! JARVIS wake status pill.
//!
//! When JARVIS is woken, a small solid pill grows at the top centre of the
//! screen and shows listening, thinking, speaking, done or error, then
//! shrinks away. This crate holds the framework-neutral parts:
//!
//! - [`PillModel`]: state machine + animation timeline, driven by explicit time.
//! - [`input_from_voice`]: maps Voice contract events to [`PillInput`].
//! - [`paint`]: software painter into premultiplied BGRA, plus the
//!   [`PillRenderer`] seam for a future UI framework.
//! - `windows::Overlay` (Windows only): topmost, click-through, no-focus window.
//!
//! The pill never captures audio; the mic meter only takes levels Voice
//! already computed. With JARVIS off it shows nothing.

mod clicks;
mod echo;
mod model;
pub mod paint;
mod send_card;
pub mod settings;
mod voice;
#[cfg(windows)]
pub mod windows;

pub use clicks::ButtonPresses;
pub use echo::{
    EchoButton, EchoConfig, EchoEvent, EchoFrame, EchoMode, EchoModel, EchoOutline, EchoState,
    OUTLINE_THICKNESS_PX,
};
pub use model::{
    ease_standard, PetPose, PillConfig, PillFrame, PillInput, PillModel, PillState, Shape,
    GUEST_WIDTH, NOTICE_HOLD, PET_LOOK_UP, PET_SLEEP_AFTER,
};
pub use paint::{paint, Canvas, Colors, EchoRenderer, PillRenderer};
pub use send_card::{paint_send_card, CardLayout, SendCard, ECHO_INPUT, SEND};
pub use voice::{apply_voice_event, input_from_voice};

/// Converts a monitor's effective DPI to the paint scale (96 DPI = 1.0).
pub fn dpi_scale(dpi: u32) -> f32 {
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

/// Left edge that centres a window of `width` physical pixels in a monitor
/// work area. Negative monitor origins work the same way as the primary one.
pub fn centered_x(work_left: i32, work_right: i32, width: i32) -> i32 {
    work_left + ((work_right - work_left) - width) / 2
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    #[test]
    fn mixed_dpi_monitors_center_the_pill_on_their_own_work_area() {
        assert_eq!(dpi_scale(0), 1.0);
        assert_eq!(dpi_scale(96), 1.0);
        assert_eq!(dpi_scale(144), 1.5);
        assert_eq!(dpi_scale(192), 2.0);
        // Left monitor with a negative origin at 100%: 640 px pill.
        assert_eq!(centered_x(-1920, 0, 640), -1280);
        // Right monitor at 150%: 640 logical px becomes 960 physical px.
        let width = (640.0 * dpi_scale(144)).round() as i32;
        assert_eq!(centered_x(1920, 3840, width), 2400);
        // Monitor left of the primary at 200%: 1280 physical px.
        let width = (640.0 * dpi_scale(192)).round() as i32;
        assert_eq!(centered_x(-3840, -1920, width), -3520);
    }
}
