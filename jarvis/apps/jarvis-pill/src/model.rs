//! The pill's state machine and animation timeline.
//!
//! Everything here is plain data driven by explicit `Instant`s, so tests can
//! step time without sleeping and any renderer (the Windows overlay, a future
//! UI framework) only has to draw the [`PillFrame`] it is given.

use std::sync::Arc;
use std::time::{Duration, Instant};

use design_tokens::pets::{self, Pet};
use notifications_core::{Notification, PolicyState, Severity, Source, SystemPresence};

/// What the pill is telling the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillState {
    Hidden,
    Listening,
    Thinking,
    Acting,
    Speaking,
    Done,
    Timer,
    Error,
}

/// Something JARVIS or Voice did. See [`crate::input_from_voice`].
#[derive(Clone, Debug, PartialEq)]
pub enum PillInput {
    /// Wake word heard (or push-to-talk pressed).
    Woken,
    /// The user started talking after the wake word.
    SpeechStarted,
    /// Final transcript handed to Core: JARVIS is thinking.
    Heard,
    Acting,
    /// TTS playback began. `duration_ms` drives the progress line.
    SpeakingStarted {
        duration_ms: Option<u64>,
    },
    /// TTS playback ended.
    SpeakingFinished,
    /// Core answered without speech (text-only reply or a finished tool).
    Answered,
    /// Cancelled, barge-in or capture ended: shrink away quietly.
    Cancelled,
    /// Something failed. `reason` is short, user-facing text.
    Failed {
        reason: String,
    },
    /// A short notice such as a finished download or an engine restart. It
    /// shows the done shape with this text and the pet hops once.
    Notice { text: String },
    /// The running timer countdown, or None when no timer is running. It stays
    /// on the pill while idle and comes back after a notice or speech.
    Countdown { text: Option<String> },
}

/// Defaults are the choices noted in `docs/jarvis/WAKE-PILL.md`.
#[derive(Clone, Debug, PartialEq)]
pub struct PillConfig {
    /// JARVIS on. Off means the pill never shows and inputs are ignored.
    pub enabled: bool,
    pub full_access: bool,
    /// Windows "Show animations" off or LyfeOS reduced motion on.
    pub reduced_motion: bool,
    /// Wake word with no speech after this collapses the pill. Voice's own
    /// wake window is 5 s; this adds a little slack.
    pub listen_timeout: Duration,
    /// Thinking longer than this shows an error instead of hanging.
    pub think_timeout: Duration,
    /// How long "done" stays before shrinking.
    pub done_hold: Duration,
    /// How long "error" stays before shrinking.
    pub error_hold: Duration,
    /// Show over full-screen apps and games. Off by default: the roadmap
    /// rules out gaming overlays and we cannot test anti-cheat from here.
    pub show_over_fullscreen: bool,
    /// The pixel pet at the left of the pill. `None` draws the rose dot.
    pub pet: Option<Arc<Pet>>,
    /// Pet size in DIP per picture pixel: 1 small, 2 medium, 3 large.
    pub pet_px: u8,
    /// Pet reactions: sleeps when idle, looks up on wake, hops once when a
    /// task or download finishes. Off keeps the pet still.
    pub pet_reactions: bool,
}

impl Default for PillConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            full_access: false,
            reduced_motion: false,
            listen_timeout: Duration::from_millis(5_500),
            think_timeout: Duration::from_secs(60),
            done_hold: Duration::from_millis(900),
            error_hold: Duration::from_millis(2_500),
            show_over_fullscreen: false,
            pet: pets::find(pets::DEFAULT),
            pet_px: 2,
            pet_reactions: true,
        }
    }
}

/// Room for a guest's name and the gap after it, in DIPs. Fits "Gemma".
pub const GUEST_WIDTH: f32 = 66.0;

/// Pill outline in device-independent pixels (1 DIP = 1 px at 100 %).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub width: f32,
    pub height: f32,
    pub opacity: f32,
}

impl Shape {
    /// The largest pill, so overlays can size their window once. Large pets
    /// (size 3) make the pill 56 DIP tall and 16 DIP wider.
    pub const MAX: Shape = Shape {
        width: 248.0 + GUEST_WIDTH + 16.0,
        height: 56.0,
        opacity: 1.0,
    };

    pub fn for_state(state: PillState) -> Shape {
        let (width, opacity) = match state {
            PillState::Hidden => (40.0, 0.0),
            PillState::Listening => (184.0, 1.0),
            PillState::Thinking => (136.0, 1.0),
            PillState::Acting => (136.0, 1.0),
            PillState::Speaking => (248.0, 1.0),
            PillState::Done => (96.0, 1.0),
            PillState::Timer => (140.0, 1.0),
            // Wide enough for the reason.
            PillState::Error => (280.0, 1.0),
        };
        let height = if state == PillState::Hidden {
            16.0
        } else {
            40.0
        };
        Shape {
            width,
            height,
            opacity,
        }
    }

    fn lerp(self, to: Shape, t: f32) -> Shape {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Shape {
            width: mix(self.width, to.width),
            height: mix(self.height, to.height),
            opacity: mix(self.opacity, to.opacity),
        }
    }
}

/// Everything a renderer needs for one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct PillFrame {
    pub state: PillState,
    pub full_access: bool,
    pub shape: Shape,
    /// Mic level 0..=1 while listening. Always 0 with reduced motion.
    pub level: f32,
    /// Speech progress 0..=1, `None` when the length is unknown.
    pub progress: Option<f32>,
    /// Thinking dots lit, 0..=3. Fills once, never loops.
    pub dots: u8,
    /// Short reason while in [`PillState::Error`].
    pub error: Option<String>,
    /// Glyph opacity, so content fades in after the outline grows.
    pub content_opacity: f32,
    pub pet: Option<PetPose>,
    /// Pet size in DIP per picture pixel: 1 small, 2 medium, 3 large.
    pub pet_px: u8,
    /// Another model the person called, such as Gemma. The pill then has
    /// another colour and carries this name.
    pub guest: Option<&'static str>,
    /// Short notice shown in the done shape, such as "Download finished".
    pub notice: Option<String>,
    /// Quiet hours: draw the pill dimmer without changing its state.
    pub dimmed: bool,
}

/// The pet and what it does right now.
#[derive(Clone, Debug, PartialEq)]
pub struct PetPose {
    pub pet: Arc<Pet>,
    /// Which of its two pictures: `false` at rest. The second picture is the
    /// closed-eyes pose used for sleeping and errors.
    pub moving: bool,
    /// In the air, hopping because the answer is there.
    pub hop: bool,
    /// Raised a little while listening after the wake word.
    pub look_up: bool,
    /// Eyes closed while idle. The pill hides when idle; the tray icon draws
    /// this pose, and the pill reports it through [`PillModel::is_sleeping`].
    pub sleeping: bool,
}

// Motion tokens (design-tokens.json): slow 300 ms, normal 200 ms.
const EXPAND: Duration = Duration::from_millis(300);
const MORPH: Duration = Duration::from_millis(200);
const COLLAPSE: Duration = Duration::from_millis(200);
const DOT_STEP: Duration = Duration::from_millis(600);
// The pet swaps pictures only while JARVIS works, then sits still.
const PET_WORK: Duration = Duration::from_millis(500);
const PET_TALK: Duration = Duration::from_millis(250);
const PET_HOP: Duration = Duration::from_millis(180);
/// Idle time before the pet is asleep (eyes closed).
pub const PET_SLEEP_AFTER: Duration = Duration::from_secs(15);
/// How long the pet looks up after the wake word.
pub const PET_LOOK_UP: Duration = Duration::from_millis(900);
/// A notice stays long enough to read.
pub const NOTICE_HOLD: Duration = Duration::from_millis(2_500);
// 60 Hz while the outline moves, 24 Hz for decorative updates (token cap).
const TRANSITION_FRAME: Duration = Duration::from_micros(16_667);
const DECORATIVE_FRAME: Duration = Duration::from_micros(41_667);

#[derive(Clone, Copy, Debug)]
struct Transition {
    from: Shape,
    to: Shape,
    start: Instant,
    length: Duration,
}

/// The pill. Feed it inputs, presence and mic levels; ask it for frames.
#[derive(Debug)]
pub struct PillModel {
    config: PillConfig,
    state: PillState,
    entered: Instant,
    transition: Transition,
    speaking: bool,
    level: f32,
    level_at: Option<Instant>,
    speak_duration: Option<Duration>,
    error: Option<String>,
    notice: Option<String>,
    countdown: Option<String>,
    /// When the last input or state change happened; idle sleep starts here.
    last_active: Instant,
    suppressed: bool,
    dimmed: bool,
    guest: Option<&'static str>,
}

impl PillModel {
    pub fn new(config: PillConfig, now: Instant) -> Self {
        let hidden = Shape::for_state(PillState::Hidden);
        Self {
            config,
            state: PillState::Hidden,
            entered: now,
            transition: Transition {
                from: hidden,
                to: hidden,
                start: now,
                length: Duration::ZERO,
            },
            speaking: false,
            level: 0.0,
            level_at: None,
            speak_duration: None,
            error: None,
            notice: None,
            countdown: None,
            last_active: now,
            suppressed: false,
            dimmed: false,
            guest: None,
        }
    }

    pub fn state(&self) -> PillState {
        self.state
    }

    pub fn config(&self) -> &PillConfig {
        &self.config
    }

    /// Quiet hours: true while the pill should draw dimmer.
    pub fn set_dimmed(&mut self, dimmed: bool) {
        self.dimmed = dimmed;
    }

    /// Turning JARVIS off hides the pill at once, mid-animation included.
    pub fn set_enabled(&mut self, enabled: bool, now: Instant) {
        self.config.enabled = enabled;
        if !enabled {
            self.snap_hidden(now);
        }
    }

    pub fn set_full_access(&mut self, enabled: bool) {
        self.config.full_access = enabled;
    }

    /// Who listens and answers now; None is JARVIS himself.
    pub fn set_guest(&mut self, guest: Option<&'static str>, now: Instant) {
        if self.guest == guest {
            return;
        }
        let from = self.shape_at(now);
        self.guest = guest;
        if self.state != PillState::Hidden {
            self.transition = Transition {
                from,
                to: self.target(self.state),
                start: now,
                length: if self.config.reduced_motion {
                    Duration::ZERO
                } else {
                    MORPH
                },
            };
        }
    }

    fn target(&self, state: PillState) -> Shape {
        let mut shape = Shape::for_state(state);
        if self.guest.is_some() && state != PillState::Hidden {
            shape.width += GUEST_WIDTH;
        }
        if state != PillState::Hidden && self.config.pet.is_some() && self.config.pet_px >= 3 {
            shape.height = 56.0;
            shape.width += 16.0;
        }
        if matches!(state, PillState::Done | PillState::Timer) {
            let text = match state {
                PillState::Timer => self.countdown.as_ref(),
                _ => self.notice.as_ref(),
            };
            if let Some(text) = text {
                let left = if self.config.pet.is_some() {
                    10.0 + self.config.pet_px.clamp(1, 3) as f32 * 16.0 + 6.0
                } else {
                    36.0
                };
                let wanted = left
                    + text.chars().count() as f32 * 7.0
                    + 24.0
                    + if self.guest.is_some() { GUEST_WIDTH } else { 0.0 };
                shape.width = shape.width.max(wanted.min(Shape::MAX.width - 2.0));
            }
        }
        shape
    }

    /// True when the pet has been idle long enough to sleep. Only with pet
    /// reactions on; the tray icon uses the same timer.
    pub fn is_sleeping(&self, now: Instant) -> bool {
        self.config.pet_reactions
            && self.config.pet.is_some()
            && self.state == PillState::Hidden
            && !self.transitioning(now)
            && now.saturating_duration_since(self.last_active) >= PET_SLEEP_AFTER
    }

    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.config.reduced_motion = reduced;
    }

    /// Re-read whenever Windows presence or Resource Engine policy changes.
    /// Uses the same sources as notifications-core.
    pub fn set_presence(&mut self, presence: SystemPresence, activity: PolicyState) {
        let busy = presence == SystemPresence::Busy || activity == PolicyState::Gaming;
        self.suppressed =
            presence == SystemPresence::Away || (busy && !self.config.show_over_fullscreen);
    }

    /// Apply one input. Returns a notification only when a failure cannot be
    /// shown on the pill (suppressed), for the caller's `Notifier`.
    pub fn apply(&mut self, input: PillInput, now: Instant) -> Option<Notification> {
        if !self.config.enabled {
            return None;
        }
        self.tick(now);
        self.last_active = now;
        let visible = self.state != PillState::Hidden;
        match input {
            PillInput::Woken => {
                self.level = 0.0;
                self.level_at = None;
                self.speaking = false;
                self.notice = None;
                self.enter(PillState::Listening, now);
            }
            PillInput::SpeechStarted if self.state == PillState::Listening => {
                self.speaking = true;
            }
            PillInput::Heard if visible => {
                self.notice = None;
                self.enter(PillState::Thinking, now)
            }
            PillInput::Acting if visible => {
                self.notice = None;
                self.enter(PillState::Acting, now)
            }
            PillInput::SpeakingStarted { duration_ms } if visible => {
                self.speak_duration = duration_ms.map(Duration::from_millis);
                self.notice = None;
                self.enter(PillState::Speaking, now);
            }
            PillInput::SpeakingFinished | PillInput::Answered if visible => {
                self.notice = None;
                self.enter(PillState::Done, now)
            }
            PillInput::Cancelled if visible => {
                self.notice = None;
                if let Some(text) = self.countdown.clone() {
                    self.notice = Some(text);
                    self.enter(PillState::Timer, now)
                } else {
                    self.enter(PillState::Hidden, now)
                }
            }
            PillInput::Failed { reason } => {
                self.notice = None;
                if self.suppressed {
                    self.snap_hidden(now);
                    return Some(failure_notification(&reason));
                }
                self.error = Some(reason);
                self.enter(PillState::Error, now);
            }
            PillInput::Notice { text } => {
                // Downloads and engine notices can arrive while the pill is
                // hidden; they still show the done shape and one hop.
                self.error = None;
                self.notice = Some(text);
                self.enter(PillState::Done, now);
            }
            PillInput::Countdown { text } => {
                let changed = self.countdown != text;
                self.countdown = text;
                if let Some(text) = self.countdown.clone() {
                    if self.state == PillState::Timer {
                        self.notice = Some(text);
                        if changed {
                            let from = self.shape_at(now);
                            let to = self.target(PillState::Timer);
                            self.transition = Transition {
                                from,
                                to,
                                start: now,
                                length: if self.config.reduced_motion {
                                    Duration::ZERO
                                } else {
                                    MORPH
                                },
                            };
                        }
                    } else if self.state == PillState::Hidden {
                        self.notice = Some(text);
                        self.enter(PillState::Timer, now);
                    }
                } else if self.state == PillState::Timer {
                    self.notice = None;
                    self.enter(PillState::Hidden, now);
                }
            }
            _ => {}
        }
        None
    }

    /// Mic level from audio Voice already captured (for example the VAD's
    /// `rms_dbfs`). Never opens a device. Ignored unless listening.
    pub fn set_mic_level_dbfs(&mut self, dbfs: f32, now: Instant) {
        if self.state != PillState::Listening || self.config.reduced_motion {
            return;
        }
        // -60 dBFS (room) .. -12 dBFS (close speech) maps to 0..1.
        let target = ((dbfs + 60.0) / 48.0).clamp(0.0, 1.0);
        let dt = self
            .level_at
            .map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f32());
        self.level_at = Some(now);
        // Fast attack, slow release, frame-rate independent.
        let tau = if target > self.level { 0.03 } else { 0.15 };
        let k = 1.0 - (-dt / tau).exp();
        self.level += (target - self.level) * if dt == 0.0 { 1.0 } else { k };
    }

    /// Handle timeouts. Call before drawing and when [`Self::next_wakeup`] passes.
    pub fn tick(&mut self, now: Instant) {
        let held = now.saturating_duration_since(self.entered);
        match self.state {
            PillState::Listening if !self.speaking && held >= self.config.listen_timeout => {
                if let Some(text) = self.countdown.clone() {
                    self.notice = Some(text);
                    self.enter(PillState::Timer, now)
                } else {
                    self.enter(PillState::Hidden, now)
                }
            }
            PillState::Thinking if held >= self.config.think_timeout => {
                self.error = Some("No answer".into());
                self.enter(PillState::Error, now);
            }
            PillState::Done if held >= self.done_hold() => {
                if let Some(text) = self.countdown.clone() {
                    self.notice = Some(text);
                    self.enter(PillState::Timer, now)
                } else {
                    self.enter(PillState::Hidden, now)
                }
            }
            PillState::Error if held >= self.config.error_hold => {
                if let Some(text) = self.countdown.clone() {
                    self.notice = Some(text);
                    self.enter(PillState::Timer, now)
                } else {
                    self.enter(PillState::Hidden, now)
                }
            }
            _ => {}
        }
    }

    /// The frame to draw, or `None` when nothing should be on screen.
    pub fn frame(&self, now: Instant) -> Option<PillFrame> {
        if !self.config.enabled || self.suppressed {
            return None;
        }
        let mut shape = self.shape_at(now);
        let hidden_marker =
            self.state == PillState::Hidden && !self.transitioning(now) && self.config.full_access;
        if self.state == PillState::Hidden && !self.transitioning(now) && !hidden_marker {
            return None;
        }
        if hidden_marker {
            shape = Shape {
                width: 40.0,
                height: 40.0,
                opacity: 1.0,
            };
        }
        let held = now.saturating_duration_since(self.entered);
        let reduced = self.config.reduced_motion;
        let progress = match (self.state, self.speak_duration) {
            (PillState::Speaking, Some(total)) if !reduced && !total.is_zero() => {
                Some((held.as_secs_f32() / total.as_secs_f32()).min(1.0))
            }
            _ => None,
        };
        let dots = match self.state {
            PillState::Thinking if reduced => 3,
            PillState::Thinking => (1 + held.as_millis() / DOT_STEP.as_millis()).min(3) as u8,
            _ => 0,
        };
        // Glyphs appear once the outline has mostly grown; hidden fades with it.
        let content_opacity = if hidden_marker {
            1.0
        } else if self.state == PillState::Hidden {
            shape.opacity
        } else {
            self.eased(now).max(if reduced { 1.0 } else { 0.0 }).powi(2)
        };
        Some(PillFrame {
            state: self.state,
            full_access: self.config.full_access,
            shape,
            level: if self.state == PillState::Listening {
                self.level
            } else {
                0.0
            },
            progress,
            dots,
            error: (self.state == PillState::Error)
                .then(|| self.error.clone())
                .flatten(),
            content_opacity,
            pet: self.config.pet.clone().map(|pet| self.pose(pet, held)),
            pet_px: self.config.pet_px.clamp(1, 3),
            guest: self.guest,
            notice: matches!(self.state, PillState::Done | PillState::Timer)
                .then(|| self.notice.clone())
                .flatten(),
            dimmed: self.dimmed,
        })
    }

    fn done_hold(&self) -> Duration {
        if self.notice.is_some() {
            NOTICE_HOLD
        } else {
            self.config.done_hold
        }
    }

    /// How long the pet keeps each picture in this state.
    fn pet_step(&self) -> Option<Duration> {
        if self.config.pet.is_none()
            || self.config.reduced_motion
            || !self.config.pet_reactions
        {
            return None;
        }
        match self.state {
            PillState::Thinking | PillState::Acting => Some(PET_WORK),
            PillState::Speaking => Some(PET_TALK),
            PillState::Done => Some(PET_HOP),
            _ => None,
        }
    }

    fn pose(&self, pet: Arc<Pet>, held: Duration) -> PetPose {
        if !self.config.pet_reactions || self.config.reduced_motion {
            return PetPose {
                pet,
                moving: false,
                hop: false,
                look_up: false,
                sleeping: false,
            };
        }
        let step = self
            .pet_step()
            .map_or(0, |step| held.as_millis() / step.as_millis());
        let hop = self.state == PillState::Done && step == 1;
        let look_up = self.state == PillState::Listening && held < PET_LOOK_UP;
        PetPose {
            pet,
            moving: match self.state {
                PillState::Done => hop,
                PillState::Error => true, // eyes closed
                _ => step % 2 == 1,
            },
            hop,
            look_up,
            sleeping: false,
        }
    }

    /// When the owner should next call `tick` and redraw. `None`: wait for input.
    pub fn next_wakeup(&self, now: Instant) -> Option<Instant> {
        if !self.config.enabled {
            return None;
        }
        let mut next: Option<Instant> = None;
        let mut at = |t: Instant| next = Some(next.map_or(t, |n: Instant| n.min(t)));
        if self.transitioning(now) {
            at(now + TRANSITION_FRAME);
        }
        if let Some(step) = self.pet_step() {
            let steps =
                (now.saturating_duration_since(self.entered)).as_millis() / step.as_millis();
            // One hop is enough.
            if self.state != PillState::Done || steps < 2 {
                at(self.entered + step * (steps as u32 + 1));
            }
        }
        let reduced = self.config.reduced_motion;
        let c = &self.config;
        match self.state {
            PillState::Hidden => {}
            PillState::Listening => {
                if !self.speaking {
                    at(self.entered + c.listen_timeout);
                }
                if c.pet_reactions
                    && c.pet.is_some()
                    && !reduced
                    && now < self.entered + PET_LOOK_UP
                {
                    // One wake-up when the look-up pose ends; no loop after.
                    at(self.entered + PET_LOOK_UP);
                }
                if !reduced {
                    at(now + DECORATIVE_FRAME); // mic meter
                }
            }
            PillState::Thinking => {
                at(self.entered + c.think_timeout);
                let next_dot = self.entered + DOT_STEP * 2;
                if !reduced && now < next_dot {
                    at(self.entered
                        + DOT_STEP * (1 + (now - self.entered).as_millis() as u32 / 600));
                }
            }
            PillState::Acting => {}
            PillState::Speaking => {
                if let Some(total) = self.speak_duration {
                    if !reduced && now < self.entered + total {
                        at(now + DECORATIVE_FRAME);
                    }
                }
            }
            PillState::Done => at(self.entered + self.done_hold()),
            PillState::Timer => {}
            PillState::Error => at(self.entered + c.error_hold),
        }
        next
    }

    fn enter(&mut self, state: PillState, now: Instant) {
        let from = self.shape_at(now);
        let length = if self.config.reduced_motion {
            Duration::ZERO
        } else if self.state == PillState::Hidden {
            EXPAND
        } else if state == PillState::Hidden {
            COLLAPSE
        } else {
            MORPH
        };
        if state != PillState::Error {
            self.error = None;
        }
        if !matches!(state, PillState::Done | PillState::Timer) {
            self.notice = None;
        }
        self.last_active = now;
        self.state = state;
        self.entered = now;
        self.transition = Transition {
            from,
            to: self.target(state),
            start: now,
            length,
        };
    }

    fn snap_hidden(&mut self, now: Instant) {
        let hidden = Shape::for_state(PillState::Hidden);
        self.state = PillState::Hidden;
        self.entered = now;
        self.error = None;
        self.notice = None;
        self.last_active = now;
        self.transition = Transition {
            from: hidden,
            to: hidden,
            start: now,
            length: Duration::ZERO,
        };
    }

    fn transitioning(&self, now: Instant) -> bool {
        now < self.transition.start + self.transition.length
    }

    fn eased(&self, now: Instant) -> f32 {
        let t = &self.transition;
        if t.length.is_zero() {
            return 1.0;
        }
        let x = now.saturating_duration_since(t.start).as_secs_f32() / t.length.as_secs_f32();
        ease_standard(x.clamp(0.0, 1.0))
    }

    fn shape_at(&self, now: Instant) -> Shape {
        let t = &self.transition;
        t.from.lerp(t.to, self.eased(now))
    }
}

/// `cubic-bezier(0.2, 0, 0, 1)`, the "standard" easing token.
pub fn ease_standard(x: f32) -> f32 {
    let (x1, y1, x2, y2) = (0.2f32, 0.0f32, 0.0f32, 1.0f32);
    let bez = |t: f32, a: f32, b: f32| {
        3.0 * (1.0 - t) * (1.0 - t) * t * a + 3.0 * (1.0 - t) * t * t * b + t * t * t
    };
    // Bisection on x(t); 20 steps is far below a pixel.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if bez(mid, x1, x2) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez((lo + hi) / 2.0, y1, y2)
}

fn failure_notification(reason: &str) -> Notification {
    let source = Source::new("jarvis").expect("valid source name");
    let body: String = reason.chars().take(200).collect();
    Notification::new(source, Severity::Warning, "JARVIS could not answer")
        .body(body)
        .dedup_key("jarvis-pill-failure")
}
