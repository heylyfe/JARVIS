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

mod echo;
mod model;
pub mod paint;
mod send_card;
pub mod settings;
mod voice;
#[cfg(windows)]
pub mod windows;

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
