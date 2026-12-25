//! When a game counts as running, and what an app remembers of it.

use crate::{Event, Values};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// How long a game has to be in front, or gone, before that counts.
#[derive(Clone, Copy, Debug)]
pub struct Dwell {
    pub enter: Duration,
    pub leave: Duration,
}

impl Default for Dwell {
    fn default() -> Self {
        Self {
            enter: Duration::from_secs(5),
            leave: Duration::from_secs(15),
        }
    }
}

/// The user's choice in the setting `gaming.mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Auto,
    On,
    Off,
}

impl Mode {
    pub fn of(values: &Values) -> Self {
        let value = values
            .get("gaming.mode")
            .and_then(|setting| setting.get("value")?.as_str());
        match value {
            Some("on") => Self::On,
            Some("off") => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// Session's side: what it saw, and what the user chose.
pub struct Gaming {
    dwell: Dwell,
    mode: Mode,
    /// The performance mode "Gaming" is on, which goes before `mode`.
    held: bool,
    seen: bool,
    /// Since when a look says the opposite of `seen`.
    other: Option<Instant>,
}

impl Gaming {
    pub fn new(dwell: Dwell) -> Self {
        Self {
            dwell,
            mode: Mode::Auto,
            held: false,
            seen: false,
            other: None,
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn hold(&mut self, held: bool) {
        self.held = held;
    }

    /// Tell what is in front now. Returns how long until it has to look again
    /// to decide; `None` when nothing is open.
    pub fn look(&mut self, game_in_front: bool, now: Instant) -> Option<Duration> {
        if game_in_front == self.seen {
            self.other = None;
            return None;
        }
        let needed = if game_in_front {
            self.dwell.enter
        } else {
            self.dwell.leave
        };
        let since = *self.other.get_or_insert(now);
        let left = needed.saturating_sub(now.duration_since(since));
        if left > Duration::ZERO {
            return Some(left);
        }
        self.seen = game_in_front;
        self.other = None;
        None
    }

    pub fn is_on(&self) -> bool {
        match self.mode {
            _ if self.held => true,
            Mode::Auto => self.seen,
            Mode::On => true,
            Mode::Off => false,
        }
    }
}

/// An app's side: the last thing Session said.
#[derive(Default)]
pub(crate) struct State(AtomicU8);

const UNKNOWN: u8 = 0;
const NO: u8 = 1;
const YES: u8 = 2;

pub(crate) static STATE: State = State(AtomicU8::new(UNKNOWN));

/// Whether a game runs, or the user turned Game mode on. `None` without
/// Session. Needs `join` or `listen` first.
pub fn gaming() -> Option<bool> {
    STATE.gaming()
}

#[cfg_attr(not(windows), allow(dead_code))]
impl State {
    pub(crate) fn heard(&self, event: &Event) {
        let state = match event {
            // Session says so right after this if a game runs.
            Event::Joined | Event::Gaming { on: false } => NO,
            Event::Gaming { on: true } => YES,
            // Nobody would say when the game ends.
            Event::Left => UNKNOWN,
            _ => return,
        };
        self.0.store(state, Ordering::Relaxed);
    }

    fn gaming(&self) -> Option<bool> {
        match self.0.load(Ordering::Relaxed) {
            UNKNOWN => None,
            state => Some(state == YES),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn a_game_counts_after_five_seconds_and_ends_after_fifteen() {
        let (mut gaming, start) = (Gaming::new(Dwell::default()), Instant::now());
        assert_eq!(gaming.look(true, start), Some(Duration::from_secs(5)));
        assert!(!gaming.is_on());
        assert_eq!(gaming.look(true, after(start, 5)), None);
        assert!(gaming.is_on());
        let wait = gaming.look(false, after(start, 60));
        assert_eq!(wait, Some(Duration::from_secs(15)));
        assert!(gaming.is_on());
        assert_eq!(gaming.look(false, after(start, 75)), None);
        assert!(!gaming.is_on());
    }

    #[test]
    fn a_short_look_elsewhere_changes_nothing() {
        let (mut gaming, start) = (Gaming::new(Dwell::default()), Instant::now());
        gaming.look(true, start);
        gaming.look(true, after(start, 5));
        gaming.look(false, after(start, 20));
        assert_eq!(gaming.look(true, after(start, 30)), None);
        // The fifteen seconds start again.
        let wait = gaming.look(false, after(start, 36));
        assert_eq!(wait, Some(Duration::from_secs(15)));
        assert!(gaming.is_on());
    }

    #[test]
    fn the_owner_wins_and_an_unknown_choice_is_automatic() {
        let mut gaming = Gaming::new(Dwell::default());
        gaming.set_mode(Mode::On);
        assert!(gaming.is_on());
        let start = Instant::now();
        gaming.look(true, start);
        gaming.look(true, after(start, 5));
        gaming.set_mode(Mode::Off);
        assert!(!gaming.is_on());
        // The performance mode is the newer and stronger word.
        gaming.hold(true);
        assert!(gaming.is_on());
        gaming.hold(false);
        assert!(!gaming.is_on());
        // The game was still being watched.
        gaming.set_mode(Mode::Auto);
        assert!(gaming.is_on());

        let mode = |value| Mode::of(&Values::from([("gaming.mode".to_owned(), value)]));
        assert_eq!(mode(json!({"type": "string", "value": "on"})), Mode::On);
        assert_eq!(mode(json!({"type": "string", "value": "off"})), Mode::Off);
        let unknown = json!({"type": "string", "value": "maybe"});
        assert_eq!(mode(unknown), Mode::Auto);
        assert_eq!(mode(json!(7)), Mode::Auto);
        assert_eq!(Mode::of(&Values::new()), Mode::Auto);
    }

    #[test]
    fn an_app_is_not_quiet_for_ever_when_session_goes() {
        let state = State::default();
        assert_eq!(state.gaming(), None);
        state.heard(&Event::Joined);
        assert_eq!(state.gaming(), Some(false));
        state.heard(&Event::Gaming { on: true });
        assert_eq!(state.gaming(), Some(true));
        // Other news says nothing about games.
        state.heard(&Event::Locked);
        assert_eq!(state.gaming(), Some(true));
        state.heard(&Event::Left);
        assert_eq!(state.gaming(), None);
    }
}
