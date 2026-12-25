//! Recorded mouse and keyboard macros: the file format, what may be kept from a
//! recording, and how a macro is found again. No Windows calls, so JARVIS and
//! the Automation window share it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_EVENTS: usize = 100_000;
pub const MAX_LENGTH_MS: u32 = 30 * 60 * 1000;
pub const MAX_NAME: usize = 60;
pub const MAX_REPEAT: u32 = 999;
/// In percent of the recorded speed.
pub const SPEEDS: [u32; 4] = [50, 100, 200, 400];
/// Two clicks within this time are a double click. Windows' own default.
const DOUBLE_CLICK_MS: u32 = 500;
/// Two clicks further apart than this are never a double click.
const DOUBLE_CLICK_PX: u32 = 4;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Move {
        x: i32,
        y: i32,
    },
    Button {
        button: Button,
        down: bool,
        x: i32,
        y: i32,
    },
    Wheel {
        amount: i32,
        sideways: bool,
        x: i32,
        y: i32,
    },
    Key {
        vk: u16,
        scan: u16,
        extended: bool,
        down: bool,
    },
}

impl Step {
    /// What is pressed or let go, and which of the two.
    fn press(self) -> Option<(Held, bool)> {
        match self {
            Self::Button { button, down, .. } => Some((Held::Button(button), down)),
            Self::Key { vk, scan, down, .. } => Some((Held::Key(vk, scan), down)),
            Self::Move { .. } | Self::Wheel { .. } => None,
        }
    }

    pub fn place(self) -> Option<(i32, i32)> {
        match self {
            Self::Move { x, y } | Self::Button { x, y, .. } | Self::Wheel { x, y, .. } => {
                Some((x, y))
            }
            Self::Key { .. } => None,
        }
    }

    /// The same step, this far to the right and down.
    pub fn moved(mut self, by: (i32, i32)) -> Self {
        if let Self::Move { x, y } | Self::Button { x, y, .. } | Self::Wheel { x, y, .. } =
            &mut self
        {
            (*x, *y) = (x.saturating_add(by.0), y.saturating_add(by.1));
        }
        self
    }

    fn let_go(self) -> Option<Self> {
        match self {
            Self::Button { button, x, y, .. } => Some(Self::Button {
                button,
                down: false,
                x,
                y,
            }),
            Self::Key {
                vk, scan, extended, ..
            } => Some(Self::Key {
                vk,
                scan,
                extended,
                down: false,
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Held {
    Button(Button),
    Key(u16, u16),
}

/// One step, `at` milliseconds after the start.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub at: u32,
    pub step: Step,
    /// What was clicked or scrolled, to find it again where it is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Window>,
}

/// A window and where it was. Not its title, which can hold private words.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    /// The program's file name, such as `notepad.exe`.
    pub app: String,
    /// See [`window_kind`].
    pub kind: String,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl Window {
    pub fn same_kind(&self, other: &Self) -> bool {
        self.app.eq_ignore_ascii_case(&other.app) && self.kind == other.kind
    }

    pub fn same_size(&self, other: &Self) -> bool {
        (self.width, self.height) == (other.width, other.height)
    }
}

/// A window class without the part that some toolkits make new at every start:
/// `HwndWrapper[App;;1b2c...]`, `ATL:00007FF6...`, `WindowsForms10.Window.8.app.0.1a2b_r6`.
pub fn window_kind(class: &str) -> &str {
    let end = [";", ":", ".app."]
        .iter()
        .filter_map(|mark| class.find(mark))
        .min();
    &class[..end.unwrap_or(class.len())]
}

/// All screens together, in pixels.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Macro {
    version: u32,
    pub name: String,
    pub screen: Screen,
    pub repeat: u32,
    pub speed: u32,
    pub events: Vec<Event>,
}

impl Macro {
    /// `None` when nothing worth keeping was recorded.
    pub fn from_recording(name: String, screen: Screen, events: Vec<Event>) -> Option<Self> {
        let events = tidy(events);
        let acts = events
            .iter()
            .any(|event| !matches!(event.step, Step::Move { .. }));
        acts.then_some(Self {
            version: 1,
            name,
            screen,
            repeat: 1,
            speed: 100,
            events,
        })
    }

    /// How long one round was when it was recorded.
    pub fn length_ms(&self) -> u32 {
        self.events.last().map_or(0, |event| event.at)
    }

    /// When every step is due, at the chosen speed. Clicks and double clicks keep
    /// their own speed, and two single clicks never become a double click.
    pub fn schedule(&self) -> Vec<u64> {
        let count = self.events.len();
        let mut own_speed = vec![false; count];
        // The step before which a click must stay a separate one, and that one.
        let mut apart = vec![None; count];
        let mut last: Option<(usize, Button, (i32, i32))> = None;
        for (index, event) in self.events.iter().enumerate() {
            let Step::Button { button, down, x, y } = event.step else {
                continue;
            };
            if let Some((before, _, place)) = last.filter(|(_, other, _)| *other == button) {
                let near = place.0.abs_diff(x) <= DOUBLE_CLICK_PX
                    && place.1.abs_diff(y) <= DOUBLE_CLICK_PX;
                let quick = event.at - self.events[before].at <= DOUBLE_CLICK_MS;
                if quick && (near || !down) {
                    own_speed[before + 1..=index].fill(true);
                } else if down && near {
                    apart[index] = Some(before);
                }
            }
            if down {
                last = Some((index, button, (x, y)));
            }
        }
        let speed = u64::from(self.speed.max(1));
        let mut due = Vec::with_capacity(count);
        let (mut now, mut before) = (0, 0);
        for (index, event) in self.events.iter().enumerate() {
            let gap = u64::from(event.at - before) * 100;
            now += if own_speed[index] {
                gap
            } else {
                gap * 100 / speed
            };
            if let Some(other) = apart[index] {
                let other: u64 = due[other];
                now = now.max((other + u64::from(DOUBLE_CLICK_MS) + 50) * 100);
            }
            before = event.at;
            due.push(now / 100);
        }
        due
    }

    pub fn clicks(&self) -> usize {
        self.count(|step| matches!(step, Step::Button { down: true, .. }))
    }

    pub fn keys(&self) -> usize {
        self.count(|step| matches!(step, Step::Key { down: true, .. }))
    }

    fn count(&self, wanted: impl Fn(Step) -> bool) -> usize {
        self.events
            .iter()
            .filter(|event| wanted(event.step))
            .count()
    }

    /// "12 clicks, 40 keys, 0:14"
    pub fn summary(&self) -> String {
        let some = |count: usize, one: &str| match count {
            1 => format!("1 {one}, "),
            _ => format!("{count} {one}s, "),
        };
        format!(
            "{}{}{}",
            some(self.clicks(), "click"),
            some(self.keys(), "key"),
            clock(self.length_ms())
        )
    }

    fn check(&self) -> Result<(), String> {
        let good = self.version == 1
            && clean_name(&self.name).as_deref() == Ok(self.name.as_str())
            && (1..=MAX_REPEAT).contains(&self.repeat)
            && SPEEDS.contains(&self.speed)
            && self.events.len() <= MAX_EVENTS
            && self.length_ms() <= MAX_LENGTH_MS
            && self.events.windows(2).all(|two| two[0].at <= two[1].at);
        good.then_some(())
            .ok_or("it is not a macro this version can play".into())
    }
}

/// "1:05"
pub fn clock(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Takes out Ctrl+Alt with one of `ours` and what follows: it stopped the
/// recording, and playing it would stop the macro. [`Macro::from_recording`]
/// drops the Ctrl and Alt that this leaves pressed.
pub fn cut_at_hotkey(events: &mut Vec<Event>, ours: &[(u32, u32)]) {
    /// The keys of `MOD_ALT`, `MOD_CONTROL`, `MOD_SHIFT` and `MOD_WIN`.
    const HELD: [(u32, [u16; 3]); 4] = [
        (1, [0x12, 0xA4, 0xA5]),
        (2, [0x11, 0xA2, 0xA3]),
        (4, [0x10, 0xA0, 0xA1]),
        (8, [0x5B, 0x5C, 0x5C]),
    ];
    let mut held: BTreeSet<u16> = BTreeSet::new();
    let stopped = events.iter().position(|event| {
        let Step::Key { vk, down, .. } = event.step else {
            return false;
        };
        if down {
            held.insert(vk);
        } else {
            held.remove(&vk);
        }
        let all = |modifiers: u32| {
            let mut needed = HELD.iter().filter(|(bit, _)| modifiers & bit != 0);
            needed.all(|(_, keys)| keys.iter().any(|key| held.contains(key)))
        };
        let is_ours = |(modifiers, key): &(u32, u32)| *key == u32::from(vk) && all(*modifiers);
        down && ours.iter().any(is_ours)
    });
    if let Some(stopped) = stopped {
        events.truncate(stopped);
    }
}

/// Removes halves: keys let go that were pressed before the recording, and keys
/// still down at its end. That also takes out the hotkeys that start and stop it.
fn tidy(events: Vec<Event>) -> Vec<Event> {
    let mut keep = vec![true; events.len()];
    let mut down: Vec<(Held, Vec<usize>)> = Vec::new();
    for (index, event) in events.iter().enumerate() {
        let Some((what, pressed)) = event.step.press() else {
            continue;
        };
        let known = down.iter().position(|(held, _)| *held == what);
        match (known, pressed) {
            // A key that is held down repeats.
            (Some(at), true) => down[at].1.push(index),
            (None, true) => down.push((what, vec![index])),
            (Some(at), false) => drop(down.swap_remove(at)),
            (None, false) => keep[index] = false,
        }
    }
    for index in down.into_iter().flat_map(|(_, presses)| presses) {
        keep[index] = false;
    }
    events
        .into_iter()
        .zip(keep)
        .filter_map(|(event, keep)| keep.then_some(event))
        .collect()
}

/// Decides which typed keys may be kept. The window that has the keyboard is
/// looked at again and again; a key stays only when the last look before it and
/// every look until after it found no password field. Anything unsure is dropped.
#[derive(Debug, Default)]
pub struct KeyGate {
    /// When the first look of the current run of safe looks was finished.
    safe_since: Option<u32>,
    waiting: Vec<Event>,
    pub dropped: usize,
}

impl KeyGate {
    pub fn key(&mut self, event: Event) {
        self.waiting.push(event);
    }

    /// The result of a look that ran from `began` to `ended`.
    pub fn looked(&mut self, began: u32, ended: u32, safe: bool) -> Vec<Event> {
        let mut kept = Vec::new();
        if !safe {
            self.safe_since = None;
            self.forget();
            return kept;
        }
        let since = *self.safe_since.get_or_insert(ended);
        for event in std::mem::take(&mut self.waiting) {
            if event.at >= began {
                self.waiting.push(event);
            } else if event.at >= since {
                kept.push(event);
            } else {
                self.count(event);
            }
        }
        kept
    }

    /// Drops what no look has cleared.
    pub fn forget(&mut self) {
        for event in std::mem::take(&mut self.waiting) {
            self.count(event);
        }
    }

    fn count(&mut self, event: Event) {
        self.dropped += usize::from(matches!(event.step, Step::Key { down: true, .. }));
    }
}

/// What a playing macro holds down, so that stopping lets go of it.
#[derive(Debug, Default)]
pub struct Holding(Vec<Step>);

impl Holding {
    pub fn sent(&mut self, step: Step) {
        let Some((what, down)) = step.press() else {
            return;
        };
        self.0
            .retain(|held| held.press().map(|(held, _)| held) != Some(what));
        if down {
            self.0.push(step);
        }
    }

    /// The steps that let go of everything, last pressed first.
    pub fn release(&mut self) -> Vec<Step> {
        let held = std::mem::take(&mut self.0);
        held.into_iter().rev().filter_map(Step::let_go).collect()
    }
}

/// A screen place as `SendInput` wants it: 0 to 65535 over all screens.
/// Windows rounds down on the way back, so this rounds up.
pub fn absolute(place: i32, start: i32, size: i32) -> i32 {
    let size = i64::from(size.max(1));
    let place = (i64::from(place) - i64::from(start)).clamp(0, size - 1);
    ((place * 65536 + size - 1) / size) as i32
}

/// A name as it is saved, or what is wrong with it.
pub fn clean_name(name: &str) -> Result<String, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        Err("Type a name first".into())
    } else if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        Err(format!("Use a name of at most {MAX_NAME} characters"))
    } else {
        Ok(name)
    }
}

/// `%APPDATA%\LyfeOS\Automation\macros`
pub fn folder(roaming: &Path) -> PathBuf {
    roaming.join("LyfeOS").join("Automation").join("macros")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved<T> {
    pub path: PathBuf,
    pub item: T,
}

/// Something with a name, kept as one JSON file in a folder of its kind.
pub trait Named: Serialize + for<'a> Deserialize<'a> {
    fn name(&self) -> &str;
    fn check(&self) -> Result<(), String>;
}

impl Named for Macro {
    fn name(&self) -> &str {
        &self.name
    }

    fn check(&self) -> Result<(), String> {
        Self::check(self)
    }
}

/// Everything saved in a folder by name, and the files that could not be read.
pub fn load<T: Named>(folder: &Path) -> (Vec<Saved<T>>, Vec<String>) {
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        match read::<T>(&path) {
            Ok(item) => found.push(Saved { path, item }),
            Err(error) => problems.push(format!(
                "{} was skipped: {error}",
                entry.file_name().to_string_lossy()
            )),
        }
    }
    found.sort_by_key(|saved| saved.item.name().to_lowercase());
    (found, problems)
}

fn read<T: Named>(path: &Path) -> Result<T, String> {
    let size = fs::metadata(path).map_err(|error| error.to_string())?.len();
    if size > MAX_BYTES {
        return Err("it is too large".into());
    }
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let item: T = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    item.check()?;
    Ok(item)
}

/// Writes the whole file or leaves the old one as it was.
pub fn save<T: Named>(path: &Path, item: &T) -> Result<(), String> {
    let write = || {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, serde_json::to_vec(item)?)?;
        fs::rename(temporary, path)
    };
    item.check()?;
    write().map_err(|error: std::io::Error| format!("Could not save: {error}"))
}

/// The one that was meant, whatever the capitals or the full stop that speech adds.
pub fn find<'a, T: Named>(saved: &'a [Saved<T>], name: &str) -> Option<&'a Saved<T>> {
    let plain = |name: &str| name.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    let wanted = plain(name);
    saved
        .iter()
        .find(|saved| plain(saved.item.name()) == wanted)
}

/// "Macro 1", or the next number that is free.
pub fn free_name<'a>(word: &str, taken: impl Iterator<Item = &'a str>) -> String {
    let taken: BTreeSet<String> = taken.map(str::to_lowercase).collect();
    (1..)
        .map(|number| format!("{word} {number}"))
        .find(|name| !taken.contains(&name.to_lowercase()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(at: u32, vk: u16, down: bool) -> Event {
        let step = Step::Key {
            vk,
            scan: vk,
            extended: false,
            down,
        };
        Event { at, step, on: None }
    }

    fn click(at: u32, down: bool) -> Event {
        let step = Step::Button {
            button: Button::Left,
            down,
            x: 5,
            y: 6,
        };
        Event { at, step, on: None }
    }

    fn sample(name: &str) -> Macro {
        let events = vec![
            click(10, true),
            click(20, false),
            key(1500, 65, true),
            key(1510, 65, false),
        ];
        Macro::from_recording(name.into(), Screen::default(), events).unwrap()
    }

    #[test]
    fn half_presses_and_the_hotkeys_are_left_out() {
        let events = vec![
            key(0, 0xA2, false),
            key(5, 65, true),
            key(9, 65, true),
            key(12, 65, false),
            click(20, true),
            click(30, false),
            key(40, 0xA2, true),
            key(50, 0xA2, true),
            key(60, 0x78, true),
        ];
        let kept = Macro::from_recording("a".into(), Screen::default(), events).unwrap();
        let times: Vec<u32> = kept.events.iter().map(|event| event.at).collect();
        assert_eq!(times, [5, 9, 12, 20, 30]);
        let only_moves = vec![
            Event {
                at: 1,
                step: Step::Move { x: 1, y: 1 },
                on: None,
            },
            key(2, 65, true),
        ];
        assert!(Macro::from_recording("a".into(), Screen::default(), only_moves).is_none());
    }

    /// All of the hotkey can be let go before the recording has ended.
    #[test]
    fn a_whole_stop_hotkey_is_left_out() {
        let mut events = vec![
            key(5, 0x78, true), // F9 alone is not the hotkey.
            key(9, 0x78, false),
            key(20, 0xA2, true),
            key(21, 0xA4, true),
            key(22, 0x78, true),
            key(23, 0x78, false),
            key(24, 0xA4, false),
            key(25, 0xA2, false),
        ];
        let mut not_ours = events.clone();
        cut_at_hotkey(&mut not_ours, &[]);
        assert_eq!(not_ours, events);
        cut_at_hotkey(&mut events, &[(3, 0x78)]);
        let kept = Macro::from_recording("a".into(), Screen::default(), events).unwrap();
        let times: Vec<u32> = kept.events.iter().map(|event| event.at).collect();
        assert_eq!(times, [5, 9]);
    }

    #[test]
    fn keys_near_a_password_field_are_dropped() {
        let mut gate = KeyGate::default();
        gate.key(key(5, 1, true)); // Before the first look ended.
        assert!(gate.looked(0, 10, true).is_empty());
        gate.key(key(15, 2, true)); // Between two safe looks.
        gate.key(key(25, 3, true)); // During the second look: waits for the next.
        assert_eq!(gate.looked(20, 30, true), [key(15, 2, true)]);
        assert_eq!(gate.looked(40, 50, true), [key(25, 3, true)]);
        gate.key(key(55, 4, true)); // The password field was reached around here.
        assert!(gate.looked(60, 70, false).is_empty());
        gate.key(key(75, 5, true)); // Typed in it, then Tab before the next look.
        assert!(gate.looked(80, 90, true).is_empty());
        gate.key(key(95, 6, true));
        gate.forget();
        assert_eq!(gate.dropped, 4);
    }

    #[test]
    fn stopping_lets_go_of_what_is_held() {
        let mut holding = Holding::default();
        for event in [
            key(0, 1, true),
            key(1, 1, true),
            key(2, 2, true),
            key(3, 2, false),
            click(4, true),
        ] {
            holding.sent(event.step);
        }
        assert_eq!(
            holding.release(),
            [click(0, false).step, key(0, 1, false).step]
        );
        assert!(holding.release().is_empty());
    }

    #[test]
    fn clicks_stay_the_same_clicks_at_every_speed() {
        let events = vec![
            click(1000, true),
            click(1080, false),
            click(1300, true), // A double click.
            click(1390, false),
            click(2300, true), // A single one, a second later.
            click(2380, false),
            key(4380, 65, true),
            key(4420, 65, false),
        ];
        let mut one = Macro::from_recording("a".into(), Screen::default(), events).unwrap();
        for speed in SPEEDS {
            one.speed = speed;
            let due = one.schedule();
            assert!(due.windows(2).all(|two| two[0] <= two[1]));
            assert_eq!(due[0], 100_000 / u64::from(speed));
            assert_eq!([due[1] - due[0], due[3] - due[2]], [80, 90], "{speed}");
            assert_eq!(due[2] - due[0], 300, "{speed}");
            assert!(due[4] - due[2] > 500, "{speed}");
        }
        one.speed = 100;
        let recorded: Vec<u64> = one.events.iter().map(|event| event.at.into()).collect();
        assert_eq!(one.schedule(), recorded);
    }

    #[test]
    fn window_kinds_are_the_same_after_a_restart() {
        for (class, kind) in [
            ("Notepad", "Notepad"),
            ("#32768", "#32768"),
            ("HwndWrapper[Paint;;1b2c-3d]", "HwndWrapper[Paint"),
            ("ATL:00007FF6A1B2", "ATL"),
            (
                "WindowsForms10.Window.8.app.0.1a2b_r6_ad1",
                "WindowsForms10.Window.8",
            ),
        ] {
            assert_eq!(window_kind(class), kind);
        }
    }

    #[test]
    fn places_survive_the_way_to_windows_and_back() {
        for (start, size) in [(0, 1920), (-2560, 6400), (0, 3), (0, 3440)] {
            for place in start..start + size {
                let sent = absolute(place, start, size);
                assert!((0..=65535).contains(&sent));
                let back = (i64::from(sent) * i64::from(size) / 65536) as i32 + start;
                assert_eq!(back, place);
            }
        }
        assert_eq!(absolute(9999, 0, 100), absolute(99, 0, 100));
    }

    #[test]
    fn macros_are_saved_renamed_and_found_by_voice() {
        let home = tempfile::tempdir().unwrap();
        let folder = folder(home.path());
        assert!(load::<Macro>(&folder).0.is_empty());
        let path = folder.join("1.json");
        let mut one = sample("Morning tabs");
        assert_eq!(one.summary(), "1 click, 1 key, 0:01");
        save(&path, &one).unwrap();
        one.name = "Éveil".into();
        one.speed = 200;
        save(&path, &one).unwrap();
        save(&folder.join("2.json"), &sample("Export")).unwrap();
        fs::write(folder.join("3.json"), "nonsense").unwrap();
        one.repeat = 0;
        assert!(save(&path, &one).is_err());
        let (saved, problems) = load::<Macro>(&folder);
        let names: Vec<&str> = saved.iter().map(|saved| saved.item.name()).collect();
        assert_eq!(names, ["Export", "Éveil"]);
        assert_eq!(problems.len(), 1);
        assert_eq!(find(&saved, " éveil. ").unwrap().path, path);
        assert!(find(&saved, "nothing").is_none());
        assert_eq!(
            free_name("Macro", ["macro 1", "Export"].into_iter()),
            "Macro 2"
        );
        assert_eq!(clean_name("  a   b ").unwrap(), "a b");
        assert!(clean_name(" ").is_err());
    }
}
