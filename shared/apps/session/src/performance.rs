//! The five performance modes: which one is on, what an app remembers of it,
//! and the two switches of Windows that a mode turns and turns back.

use crate::{Event, Values};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

/// The user's choice in the setting `performance.mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Performance {
    #[default]
    Normal,
    /// Quiet as if a game runs: [`crate::gaming`] says so too.
    Gaming,
    /// Uses less power: background checks come less often.
    Saver,
    /// Uses less memory: background work stops and the AI model is let go.
    Minimal,
    /// The AI model stays loaded and the PC stays awake.
    Ai,
}

impl Performance {
    const ALL: [Self; 5] = [
        Self::Normal,
        Self::Gaming,
        Self::Saver,
        Self::Minimal,
        Self::Ai,
    ];

    /// As the settings file and the pipe write it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Gaming => "gaming",
            Self::Saver => "saver",
            Self::Minimal => "minimal",
            Self::Ai => "ai",
        }
    }

    pub fn of(values: &Values) -> Self {
        let value = values
            .get("performance.mode")
            .and_then(|setting| setting.get("value")?.as_str());
        let known = Self::ALL.into_iter().find(|mode| Some(mode.id()) == value);
        known.unwrap_or_default()
    }
}

/// An app's side: the last thing Session said.
#[derive(Default)]
pub(crate) struct State(AtomicU8);

pub(crate) static STATE: State = State(AtomicU8::new(0));

/// The mode that is on. Normal without Session. Needs `join` or `listen` first.
pub fn performance() -> Performance {
    STATE.mode()
}

#[cfg_attr(not(windows), allow(dead_code))]
impl State {
    pub(crate) fn heard(&self, event: &Event) {
        let mode = match event {
            Event::Performance { mode } => *mode,
            // Session says so right after this if it is another one. Without
            // Session nobody would say when it ends.
            Event::Joined | Event::Left => Performance::Normal,
            _ => return,
        };
        self.0.store(mode as u8, Ordering::Relaxed);
    }

    fn mode(&self) -> Performance {
        Performance::ALL[usize::from(self.0.load(Ordering::Relaxed))]
    }
}

/// What a mode may change in Windows. Power plans are GUIDs as numbers.
pub trait Pc {
    fn animations(&self) -> bool;
    fn set_animations(&mut self, on: bool);
    fn plan(&self) -> Option<u128>;
    fn set_plan(&mut self, plan: u128);
    fn saver_plan(&self) -> u128;
}

/// How it was before a mode changed it. Kept in a file, so it is also undone
/// after a crash.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undo {
    /// The animations were on.
    #[serde(default)]
    pub animations: bool,
    /// The power plan that was in use, in hexadecimal.
    #[serde(default)]
    pub plan: Option<String>,
}

impl Undo {
    pub fn read(file: &Path) -> Self {
        let text = std::fs::read(file).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    /// `false` when it could not be kept. Nothing may be changed then.
    pub fn write(&self, file: &Path) -> bool {
        if *self == Self::default() {
            let gone = std::fs::remove_file(file);
            return gone.is_ok() || !file.exists();
        }
        let folder = file.parent().unwrap_or(file);
        let text = serde_json::to_vec(self).expect("an undo serialises");
        let new = file.with_extension("new");
        std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(&new, text))
            .and_then(|()| std::fs::rename(&new, file))
            .is_ok()
    }
}

/// Makes Windows fit `mode`. What the user changed by hand since then wins.
pub fn apply_mode(
    mode: Performance,
    undo: &mut Undo,
    pc: &mut impl Pc,
    keep: impl Fn(&Undo) -> bool,
) {
    let still = matches!(mode, Performance::Saver | Performance::Minimal);
    let (animations, plan, saver) = (pc.animations(), pc.plan(), pc.saver_plan());
    let mut next = undo.clone();
    let stops = still && animations;
    next.animations |= stops;
    let saves = mode == Performance::Saver && plan.is_some_and(|plan| plan != saver);
    if saves {
        next.plan = plan.map(|plan| format!("{plan:032x}"));
    }
    // First on disk, then in Windows: a crash in between loses nothing.
    if next != *undo && !keep(&next) {
        return;
    }
    if stops {
        pc.set_animations(false);
    }
    if saves {
        pc.set_plan(saver);
    }
    if !still && next.animations {
        if !animations {
            pc.set_animations(true);
        }
        next.animations = false;
    }
    if mode != Performance::Saver {
        let before = next.plan.take();
        let before = before.and_then(|plan| u128::from_str_radix(&plan, 16).ok());
        if let Some(before) = before.filter(|_| plan == Some(saver)) {
            pc.set_plan(before);
        }
    }
    keep(&next);
    *undo = next;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BALANCED: u128 = 1;
    const SAVER: u128 = 2;
    const OWN: u128 = 3;

    #[derive(Debug, PartialEq)]
    struct Fake {
        animations: bool,
        plan: Option<u128>,
    }

    impl Pc for Fake {
        fn animations(&self) -> bool {
            self.animations
        }
        fn set_animations(&mut self, on: bool) {
            self.animations = on;
        }
        fn plan(&self) -> Option<u128> {
            self.plan
        }
        fn set_plan(&mut self, plan: u128) {
            self.plan = Some(plan);
        }
        fn saver_plan(&self) -> u128 {
            SAVER
        }
    }

    fn pc(animations: bool, plan: u128) -> Fake {
        let plan = Some(plan);
        Fake { animations, plan }
    }

    fn go(mode: Performance, undo: &mut Undo, pc: &mut Fake) {
        apply_mode(mode, undo, pc, |_| true);
    }

    #[test]
    fn the_saved_words_are_the_ones_of_settings_and_of_the_pipe() {
        for (mode, (id, ..)) in Performance::ALL.into_iter().zip(settings_modes()) {
            let value = json!({"type": "string", "value": id});
            let values = Values::from([("performance.mode".to_owned(), value)]);
            assert_eq!(Performance::of(&values), mode);
            assert_eq!(serde_json::to_value(mode).unwrap(), id);
        }
        let turbo = json!({"type": "string", "value": "turbo"});
        for odd in [turbo, json!(7)] {
            let values = Values::from([("performance.mode".to_owned(), odd)]);
            assert_eq!(Performance::of(&values), Performance::Normal);
        }
        assert_eq!(Performance::of(&Values::new()), Performance::Normal);
    }

    fn settings_modes() -> [(&'static str, &'static str, &'static str); 5] {
        settings::PERFORMANCE_MODES
    }

    #[test]
    fn an_app_is_normal_again_when_session_goes() {
        let state = State::default();
        let mode = Performance::Minimal;
        state.heard(&Event::Performance { mode });
        state.heard(&Event::Locked);
        assert_eq!(state.mode(), mode);
        state.heard(&Event::Left);
        assert_eq!(state.mode(), Performance::Normal);
    }

    #[test]
    fn every_mode_leaves_windows_as_it_was() {
        for mode in Performance::ALL {
            for before in [(true, BALANCED), (false, OWN), (true, SAVER)] {
                let (mut windows, mut undo) = (pc(before.0, before.1), Undo::default());
                go(mode, &mut undo, &mut windows);
                let still = matches!(mode, Performance::Saver | Performance::Minimal);
                assert_eq!(windows.animations, before.0 && !still);
                let saves = mode == Performance::Saver;
                assert_eq!(windows.plan, Some(if saves { SAVER } else { before.1 }));
                go(Performance::Normal, &mut undo, &mut windows);
                assert_eq!(windows, pc(before.0, before.1), "{mode:?}");
                assert_eq!(undo, Undo::default());
            }
        }
    }

    #[test]
    fn from_saver_to_minimal_only_the_plan_comes_back() {
        let (mut windows, mut undo) = (pc(true, OWN), Undo::default());
        go(Performance::Saver, &mut undo, &mut windows);
        go(Performance::Minimal, &mut undo, &mut windows);
        assert_eq!(windows, pc(false, OWN));
        go(Performance::Ai, &mut undo, &mut windows);
        assert_eq!(windows, pc(true, OWN));
    }

    #[test]
    fn a_plan_picked_by_hand_stays() {
        let (mut windows, mut undo) = (pc(true, BALANCED), Undo::default());
        go(Performance::Saver, &mut undo, &mut windows);
        windows.plan = Some(OWN);
        go(Performance::Normal, &mut undo, &mut windows);
        assert_eq!(windows, pc(true, OWN));
    }

    #[test]
    fn after_a_crash_or_a_new_sign_in_the_first_state_is_still_known() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("Session/undo.json");
        let keep = |undo: &Undo| undo.write(&file);
        let mut windows = pc(true, OWN);
        apply_mode(
            Performance::Saver,
            &mut Undo::read(&file),
            &mut windows,
            keep,
        );
        // Session is gone. Windows gave the animations back, not the plan.
        windows.animations = true;
        apply_mode(
            Performance::Saver,
            &mut Undo::read(&file),
            &mut windows,
            keep,
        );
        assert_eq!(windows, pc(false, SAVER));
        apply_mode(
            Performance::Normal,
            &mut Undo::read(&file),
            &mut windows,
            keep,
        );
        assert_eq!(windows, pc(true, OWN));
        assert!(!file.exists());
    }

    #[test]
    fn nothing_changes_when_the_way_back_cannot_be_kept() {
        let (mut windows, mut undo) = (pc(true, BALANCED), Undo::default());
        apply_mode(Performance::Saver, &mut undo, &mut windows, |_| false);
        assert_eq!(windows, pc(true, BALANCED));
    }
}
