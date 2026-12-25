//! Who is listening, which apps are running, and when to start one again.

use crate::{Event, Performance, Running, Stopped};
use std::collections::BTreeMap;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::time::{Duration, Instant};

/// How long before each new start. After the last one, Session gives up until
/// the app has been quiet for [`WINDOW`].
const DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];
const WINDOW: Duration = Duration::from_secs(600);
/// Events a slow program may be behind by before it is cut off.
const BEHIND: usize = 64;
const REMEMBERED: usize = 10;

#[derive(Default)]
pub struct Hub {
    listeners: Vec<(u32, SyncSender<String>)>,
    /// By process id. `None` only listens.
    processes: BTreeMap<u32, Option<String>>,
    crashes: BTreeMap<String, Vec<Instant>>,
    stopped: Vec<Stopped>,
    ending: bool,
    gaming: bool,
    performance: Performance,
}

/// What to do about an app that stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Nothing,
    StartAfter(Duration),
}

impl Hub {
    /// Add a listener. `true` when this process is new, so somebody has to
    /// wait for it to end and then call [`Hub::ended`].
    pub fn join(&mut self, pid: u32, app: Option<String>) -> (Receiver<String>, bool) {
        let (sender, receiver) = sync_channel(BEHIND);
        let known = self.processes.get(&pid).cloned();
        let named = known.clone().flatten().is_none();
        if let Some(app) = app.filter(|_| named) {
            self.publish(&Event::AppStarted(Running {
                app: app.clone(),
                pid,
            }));
            self.processes.insert(pid, Some(app));
        } else if known.is_none() {
            self.processes.insert(pid, None);
        }
        let mode = self.performance;
        let game = self.gaming.then_some(Event::Gaming { on: true });
        let other = (mode != Performance::Normal).then_some(Event::Performance { mode });
        for event in [game, other].into_iter().flatten() {
            let line = serde_json::to_string(&event);
            let _ = sender.try_send(line.expect("events serialise"));
        }
        self.listeners.push((pid, sender));
        (receiver, known.is_none())
    }

    /// Tell everyone. A program that does not read is cut off, so it can never
    /// hold up the others; it connects again and gets [`Event::Joined`].
    pub fn publish(&mut self, event: &Event) {
        let line = serde_json::to_string(event).expect("events serialise");
        self.listeners
            .retain(|(_, listener)| listener.try_send(line.clone()).is_ok());
    }

    /// Say it when it changes. Who joins later hears it on joining.
    pub fn set_gaming(&mut self, on: bool) {
        if self.gaming != on {
            self.gaming = on;
            self.publish(&Event::Gaming { on });
        }
    }

    /// The same for the performance mode. `true` when it changed.
    pub fn set_performance(&mut self, mode: Performance) -> bool {
        let changed = self.performance != mode;
        if changed {
            self.performance = mode;
            self.publish(&Event::Performance { mode });
        }
        changed
    }

    pub fn performance(&self) -> Performance {
        self.performance
    }

    pub fn is_gaming(&self) -> bool {
        self.gaming
    }

    /// The process has ended with `code`. Zero is on purpose.
    pub fn ended(&mut self, pid: u32, code: u32, now: Instant) -> Next {
        self.listeners.retain(|(listener, _)| *listener != pid);
        let Some(app) = self.processes.remove(&pid).flatten() else {
            return Next::Nothing;
        };
        let next = if code == 0 || self.ending || self.is_running(&app) {
            Next::Nothing
        } else {
            let crashes = self.crashes.entry(app.clone()).or_default();
            crashes.retain(|at| now.duration_since(*at) < WINDOW);
            crashes.push(now);
            DELAYS
                .get(crashes.len() - 1)
                .map_or(Next::Nothing, |delay| Next::StartAfter(*delay))
        };
        let stopped = Stopped {
            app,
            code,
            restarting: next != Next::Nothing,
        };
        self.publish(&Event::AppStopped(stopped.clone()));
        if self.stopped.len() == REMEMBERED {
            self.stopped.remove(0);
        }
        self.stopped.push(stopped);
        next
    }

    pub fn is_running(&self, app: &str) -> bool {
        self.processes
            .values()
            .any(|known| known.as_deref() == Some(app))
    }

    /// Windows is signing out, so apps that stop now stay stopped. `false`
    /// when the user cancelled that.
    pub fn set_ending(&mut self, ending: bool) {
        self.ending = ending;
    }

    /// Whether `app` should still be started once its delay is over.
    pub fn wants(&self, app: &str) -> bool {
        !self.ending && !self.is_running(app)
    }

    pub fn running(&self) -> Vec<Running> {
        self.processes
            .iter()
            .filter_map(|(pid, app)| {
                Some(Running {
                    app: app.clone()?,
                    pid: *pid,
                })
            })
            .collect()
    }

    pub fn stopped(&self) -> Vec<Stopped> {
        self.stopped.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(hub: &mut Hub, pid: u32) -> Receiver<String> {
        let (events, new) = hub.join(pid, Some("helper".into()));
        assert!(new);
        events
    }

    #[test]
    fn a_crash_starts_the_app_again_with_longer_waits_and_then_not() {
        let mut hub = Hub::default();
        let start = Instant::now();
        for (pid, delay) in DELAYS.iter().enumerate() {
            helper(&mut hub, pid as u32);
            assert_eq!(hub.ended(pid as u32, 1, start), Next::StartAfter(*delay));
        }
        helper(&mut hub, 9);
        assert_eq!(hub.ended(9, 1, start), Next::Nothing);
        assert!(!hub.stopped().last().unwrap().restarting);
        // Started by hand, and fine for a while.
        helper(&mut hub, 10);
        assert_eq!(
            hub.ended(10, 1, start + WINDOW),
            Next::StartAfter(DELAYS[0])
        );
    }

    #[test]
    fn nothing_starts_after_an_exit_on_purpose_or_at_sign_out() {
        let mut hub = Hub::default();
        let now = Instant::now();
        helper(&mut hub, 1);
        assert_eq!(hub.ended(1, 0, now), Next::Nothing);
        helper(&mut hub, 2);
        hub.set_ending(true);
        assert_eq!(hub.ended(2, 1, now), Next::Nothing);
        assert!(!hub.wants("helper"));
        hub.set_ending(false);
        assert!(hub.wants("helper"));
        // Another one is still running.
        helper(&mut hub, 3);
        helper(&mut hub, 4);
        assert_eq!(hub.ended(3, 1, now), Next::Nothing);
        assert!(!hub.wants("helper"));
        // Only listening, such as `session watch`.
        hub.join(5, None);
        assert_eq!(hub.ended(5, 1, now), Next::Nothing);
    }

    #[test]
    fn a_process_that_connects_again_is_followed_once() {
        let mut hub = Hub::default();
        helper(&mut hub, 1);
        let (_events, new) = hub.join(1, Some("helper".into()));
        assert!(!new);
        assert_eq!(hub.running().len(), 1);
    }

    #[test]
    fn a_program_that_does_not_read_is_cut_off_and_the_others_are_not() {
        let mut hub = Hub::default();
        let (stuck, _) = hub.join(1, None);
        let (reads, _) = hub.join(2, None);
        for _ in 0..=BEHIND {
            hub.publish(&Event::DisplayChanged);
            assert_eq!(reads.recv().unwrap(), r#"{"event":"display_changed"}"#);
        }
        assert_eq!(stuck.iter().count(), BEHIND);
        assert_eq!(hub.listeners.len(), 1);
    }

    #[test]
    fn a_game_is_told_once_and_to_an_app_that_starts_during_it() {
        let mut hub = Hub::default();
        let (early, _) = hub.join(1, None);
        hub.set_gaming(true);
        hub.set_gaming(true);
        let (late, _) = hub.join(2, None);
        hub.set_gaming(false);
        let on = r#"{"event":"gaming","on":true}"#;
        let off = r#"{"event":"gaming","on":false}"#;
        assert_eq!(early.try_iter().collect::<Vec<_>>(), [on, off]);
        assert_eq!(late.try_iter().collect::<Vec<_>>(), [on, off]);
    }

    #[test]
    fn a_mode_is_told_once_and_to_an_app_that_starts_during_it() {
        let mut hub = Hub::default();
        let (early, _) = hub.join(1, None);
        let mode = Performance::Minimal;
        assert!(hub.set_performance(mode));
        assert!(!hub.set_performance(mode));
        let (late, _) = hub.join(2, None);
        hub.set_performance(Performance::Normal);
        let minimal = r#"{"event":"performance","mode":"minimal"}"#;
        let normal = r#"{"event":"performance","mode":"normal"}"#;
        assert_eq!(early.try_iter().collect::<Vec<_>>(), [minimal, normal]);
        assert_eq!(late.try_iter().collect::<Vec<_>>(), [minimal, normal]);
    }
}
