use crate::model::ease_standard;
use crate::send_card::SendCard;
use notifications_core::{PolicyState, SystemPresence};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_micros(16_667);
pub const OUTLINE_THICKNESS_PX: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EchoMode {
    Guide,
    Drive,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EchoEvent {
    Connected {
        mode: EchoMode,
    },
    Pointing,
    Acting,
    WaitingForYou,
    /// Nothing is sent before the person has seen it and pressed Send.
    Sending(Arc<SendCard>),
    /// It points at something the person does themselves, then goes on.
    YourTurn,
    /// It waits until something shows on the screen, and leaves the mouse alone.
    Watching,
    /// The person took the mouse; a button offers to go on.
    Paused,
    /// The panic stop froze every mouse and keyboard action.
    Frozen,
    /// The person resumed Echo after a panic stop.
    Resumed,
    Done,
    Stopped,
    Disconnected,
    Heartbeat,
}

/// What a person pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EchoButton {
    /// Continue, or Next.
    GoOn,
    /// Stop every mouse and keyboard action now.
    Freeze,
    /// Let Echo go on after a freeze.
    Resume,
    Send {
        card: u64,
        yes: bool,
    },
}

impl EchoButton {
    pub fn label(self) -> &'static str {
        match self {
            Self::GoOn => "Continue",
            Self::Freeze => "Freeze",
            Self::Resume => "Resume",
            Self::Send { .. } => "Send",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EchoState {
    Hidden,
    Pointing,
    Acting,
    WaitingForYou,
    Sending,
    YourTurn,
    Watching,
    Paused,
    Frozen,
    Done,
    Stopped,
}

impl EchoState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hidden => "",
            Self::Pointing => "Echo · pointing",
            Self::Acting => "Echo · acting",
            Self::WaitingForYou => "Echo · waiting for you",
            Self::Sending => "Echo · send this?",
            Self::YourTurn => "Your turn",
            Self::Watching => "Echo · watching for it",
            Self::Paused => "Want me to continue?",
            Self::Frozen => "Echo · stopped",
            Self::Done => "Echo · done",
            Self::Stopped => "Echo · stopped",
        }
    }

    fn detail(self) -> Option<&'static str> {
        match self {
            Self::Pointing | Self::Acting | Self::WaitingForYou | Self::Watching => {
                Some("Esc Esc to stop")
            }
            Self::YourTurn => Some("Say stop to end"),
            Self::Frozen => Some("Actions frozen — apps stay open; past clicks stay"),
            Self::Hidden | Self::Sending | Self::Paused | Self::Done | Self::Stopped => None,
        }
    }

    /// The words on the pill's button, when it has one.
    pub fn button(self) -> Option<&'static str> {
        match self.button_action()? {
            EchoButton::GoOn if self == Self::YourTurn => Some("Next"),
            action => Some(action.label()),
        }
    }

    /// What the pill's button does, when it has one.
    pub fn button_action(self) -> Option<EchoButton> {
        match self {
            Self::Paused | Self::YourTurn => Some(EchoButton::GoOn),
            Self::Frozen => Some(EchoButton::Resume),
            Self::Pointing | Self::Acting | Self::WaitingForYou | Self::Watching | Self::Sending => {
                Some(EchoButton::Freeze)
            }
            Self::Hidden | Self::Done | Self::Stopped => None,
        }
    }

    fn terminal(self) -> bool {
        matches!(self, Self::Done | Self::Stopped)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EchoConfig {
    pub show_pill: bool,
    pub show_outline: bool,
    pub reduced_motion: bool,
    pub show_over_fullscreen: bool,
    pub watchdog_timeout: Duration,
    pub fade_duration: Duration,
}

impl Default for EchoConfig {
    fn default() -> Self {
        Self {
            show_pill: true,
            show_outline: true,
            reduced_motion: false,
            show_over_fullscreen: false,
            watchdog_timeout: Duration::from_secs(2),
            fade_duration: Duration::from_millis(200),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EchoOutline {
    pub opacity: f32,
    pub thickness_px: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EchoFrame {
    pub state: EchoState,
    pub label: &'static str,
    pub detail: Option<&'static str>,
    pub opacity: f32,
    pub show_pill: bool,
    /// Shown in place of the pill.
    pub card: Option<Arc<SendCard>>,
    pub outline: Option<EchoOutline>,
}

impl EchoFrame {
    /// Names of the buttons in this frame, in button order. A click counts
    /// only when the name stays the same from mouse down to mouse up, so a
    /// different button at the same place never gets the click.
    pub fn button_keys(&self) -> Vec<String> {
        match (&self.card, self.state.button_action()) {
            (Some(card), _) => (0..2)
                .map(|index| format!("send:{}:{index}", card.id))
                .collect(),
            (None, Some(action)) => vec![format!("{:?}:{action:?}", self.state)],
            (None, None) => Vec::new(),
        }
    }
}

#[derive(Debug)]
pub struct EchoModel {
    config: EchoConfig,
    state: EchoState,
    mode: EchoMode,
    card: Option<Arc<SendCard>>,
    entered: Instant,
    visible_since: Option<Instant>,
    outline_since: Option<Instant>,
    last_event: Instant,
    suppressed: bool,
    connected: bool,
}

impl EchoModel {
    pub fn new(config: EchoConfig, now: Instant) -> Self {
        Self {
            config,
            state: EchoState::Hidden,
            mode: EchoMode::Other,
            card: None,
            entered: now,
            visible_since: None,
            outline_since: None,
            last_event: now,
            suppressed: false,
            connected: false,
        }
    }

    pub fn state(&self) -> EchoState {
        self.state
    }

    pub fn config(&self) -> &EchoConfig {
        &self.config
    }

    pub fn set_presence(&mut self, presence: SystemPresence, activity: PolicyState) {
        let busy = presence == SystemPresence::Busy || activity == PolicyState::Gaming;
        self.suppressed =
            presence == SystemPresence::Away || (busy && !self.config.show_over_fullscreen);
    }

    pub fn apply(&mut self, event: EchoEvent, now: Instant) {
        self.last_event = now;
        match event {
            EchoEvent::Connected { mode } => {
                self.snap_hidden(now);
                self.mode = mode;
                self.connected = true;
            }
            EchoEvent::Pointing => self.enter_active(EchoState::Pointing, now),
            EchoEvent::Acting => self.enter_active(EchoState::Acting, now),
            EchoEvent::WaitingForYou => self.enter_active(EchoState::WaitingForYou, now),
            EchoEvent::Sending(card) => {
                self.enter_active(EchoState::Sending, now);
                self.card = Some(card);
            }
            EchoEvent::YourTurn => self.enter_active(EchoState::YourTurn, now),
            EchoEvent::Watching => self.enter_active(EchoState::Watching, now),
            EchoEvent::Paused => self.enter_active(EchoState::Paused, now),
            EchoEvent::Frozen => self.enter_active(EchoState::Frozen, now),
            EchoEvent::Resumed => {
                if self.state == EchoState::Frozen {
                    self.snap_hidden(now);
                }
            }
            EchoEvent::Done => self.enter_terminal(EchoState::Done, now),
            EchoEvent::Stopped => self.enter_terminal(EchoState::Stopped, now),
            EchoEvent::Disconnected => {
                self.snap_hidden(now);
                self.mode = EchoMode::Other;
                self.connected = false;
            }
            EchoEvent::Heartbeat => {}
        }
    }

    pub fn tick(&mut self, now: Instant) {
        if self.state == EchoState::Hidden {
            return;
        }
        if now.saturating_duration_since(self.last_event) >= self.config.watchdog_timeout {
            self.connected = false;
            self.snap_hidden(now);
            return;
        }
        if self.state.terminal()
            && now.saturating_duration_since(self.entered) >= self.config.fade_duration
        {
            self.snap_hidden(now);
        }
    }

    pub fn frame(&self, now: Instant) -> Option<EchoFrame> {
        if self.state == EchoState::Hidden || self.suppressed {
            return None;
        }
        let opacity = self.opacity(now);
        let outline = self.outline(now);
        let card = self
            .card
            .clone()
            .filter(|_| self.state == EchoState::Sending);
        // A question is not an indicator that can be turned off.
        let show_pill = (self.config.show_pill || card.is_some()) && opacity > 0.0;
        if !show_pill && outline.is_none_or(|outline| outline.opacity <= 0.0) {
            return None;
        }
        Some(EchoFrame {
            state: self.state,
            label: self.state.label(),
            detail: self.state.detail(),
            opacity,
            show_pill,
            card,
            outline,
        })
    }

    pub fn next_wakeup(&self, now: Instant) -> Option<Instant> {
        if self.state == EchoState::Hidden || self.suppressed {
            return None;
        }
        let mut next = self.last_event + self.config.watchdog_timeout;
        let mut at = |candidate: Instant| {
            if candidate > now && candidate < next {
                next = candidate;
            }
        };
        if self.state.terminal() {
            at(self.entered + self.config.fade_duration);
        }
        if self.opacity(now) < 1.0
            || self
                .outline(now)
                .is_some_and(|outline| outline.opacity < 1.0)
        {
            at(now + FRAME);
        }
        Some(next)
    }

    fn enter_active(&mut self, state: EchoState, now: Instant) {
        if !self.connected {
            return;
        }
        if matches!(
            self.state,
            EchoState::Hidden | EchoState::Done | EchoState::Stopped
        ) {
            self.visible_since = Some(now);
        }
        self.state = state;
        self.entered = now;
        self.update_outline(now);
    }

    fn enter_terminal(&mut self, state: EchoState, now: Instant) {
        if !self.connected || self.state == EchoState::Hidden {
            return;
        }
        self.state = state;
        self.entered = now;
        self.outline_since = None;
        if self.config.reduced_motion || self.config.fade_duration.is_zero() {
            self.snap_hidden(now);
        }
    }

    fn update_outline(&mut self, now: Instant) {
        let needed = self.state == EchoState::Acting
            && self.mode == EchoMode::Drive
            && self.config.show_outline;
        if needed && self.outline_since.is_none() {
            self.outline_since = Some(now);
        } else if !needed {
            self.outline_since = None;
        }
    }

    fn outline(&self, now: Instant) -> Option<EchoOutline> {
        if self.state != EchoState::Acting
            || self.mode != EchoMode::Drive
            || !self.config.show_outline
        {
            return None;
        }
        let since = self.outline_since?;
        Some(EchoOutline {
            opacity: self.motion(now, since),
            thickness_px: OUTLINE_THICKNESS_PX,
        })
    }

    fn opacity(&self, now: Instant) -> f32 {
        if self.state.terminal() {
            let elapsed = now.saturating_duration_since(self.entered);
            if self.config.reduced_motion || self.config.fade_duration.is_zero() {
                0.0
            } else {
                let progress = (elapsed.as_secs_f32() / self.config.fade_duration.as_secs_f32())
                    .clamp(0.0, 1.0);
                1.0 - ease_standard(progress)
            }
        } else {
            self.visible_since
                .map(|since| self.motion(now, since))
                .unwrap_or(0.0)
        }
    }

    fn motion(&self, now: Instant, since: Instant) -> f32 {
        if self.config.reduced_motion || self.config.fade_duration.is_zero() {
            return 1.0;
        }
        ease_standard(
            (now.saturating_duration_since(since).as_secs_f32()
                / self.config.fade_duration.as_secs_f32())
            .clamp(0.0, 1.0),
        )
    }

    fn snap_hidden(&mut self, now: Instant) {
        self.state = EchoState::Hidden;
        self.entered = now;
        self.visible_since = None;
        self.outline_since = None;
    }
}
