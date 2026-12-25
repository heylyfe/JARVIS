//! One page as controls and marks. Everything to press is a real Windows
//! control, so that the keyboard and Narrator know it.

use super::paint::{rect, Font, Ink};
use super::{wheel_to_page, Fonts, Pictures, View};
use crate::system;
use design_tokens::pets::{self, Pet};
use design_tokens::ui::win32::canvas::{self, Canvas, Look};
use design_tokens::ui::win32::{self, wide};
use design_tokens::ui::Metrics;
use hotkeys::{Group, Saved, Shortcut};
use settings::night::DARK_WHEN;
use settings::{
    SettingRule, SettingSchema, SettingValue, ECHO_CLIS, ECHO_ENGINES, ECHO_FAVORITES,
    JARVIS_PILL_COMPANION,
};
use settings_app::checkup;
use settings_app::extras::EXTRAS;
use settings_app::measure::Runs;
use settings_app::models::{engine_name, has_address, picked, Kind, Lists, Pick, Slot};
use settings_app::prefs::PREFS;
use settings_app::startup::{From, Startup};
use settings_app::tracking::{is_tracking, SENDERS};
use settings_app::whole_pc;
use settings_app::{
    choice_name, describe, place_of, search, show, spots, Block, Card, Found, Row, Store, Unit,
    PAGES, PLACES,
};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

pub const FIRST: i32 = 1000;
/// The gap between cards, and how far a card's words are from its edge.
const GAP: i32 = 16;
const SIDE: i32 = 20;
/// A search shows this many settings, best first.
const MOST_FOUND: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Switch(String),
    Pick(String, SettingValue),
    Menu(String),
    /// The menu of models.
    Models(Slot),
    /// The same, at the page that adds a program.
    /// The page that adds a program or an engine of this kind.
    AddTo(Kind),
    Slide(String),
    Volume,
    /// Waits for new keys, or puts the usual ones back.
    Keys(Shortcut),
    UsualKeys(Shortcut),
    AllUsualKeys,
    Edit(String),
    /// A box for the code of a new pet.
    Adopt,
    Link(&'static str),
    Go(View),
    Undo(u64),
    Picture(usize),
    MyPicture,
    Desktop,
    Lock,
    PutBack,
    Tile(usize),
    Startup(Startup),
    Pet(String),
    /// The startup picture, on the whole screen.
    Play,
    NoTracking,
    /// One of `tracking::SENDERS`.
    Sender(usize),
    /// One of `whole_pc::ALL`.
    Whole(whole_pc::Whole),
    /// How a game runs now, before or after (`true`) the change.
    Measure(bool),
    AmdPage,
    /// Calendar from the taskbar clock.
    Clock,
    GetWindhawk,
    OpenWindhawk,
    OnlyExplorer,
    CopyAddOn,
    RemoveWindhawk,
    RemoveEdge,
    GetEdge,
    /// One of `extras::EXTRAS`: remove it, or its page in the Store.
    Remove(usize),
    /// All that are not optional.
    RemoveAll,
    GetBack(usize),
}

pub enum Face {
    Switch,
    Button(Look),
    /// Words in the accent colour.
    Words,
    Link,
    Menu,
    /// A menu with the logo of what runs the model, and its name.
    Model(Pick, String),
    Segment,
    Tile(usize),
    Pet(Option<Arc<Pet>>),
    Picture(usize),
    Plus,
}

pub struct Part {
    pub hwnd: HWND,
    pub act: Act,
    pub face: Face,
    pub label: String,
    /// What Narrator says before the state, such as the setting's name.
    pub says: String,
    pub on: bool,
    pub on_card: bool,
    /// The number beside a slider.
    pub beside: HWND,
}

pub struct Page {
    pub parts: Vec<Part>,
    pub inks: Vec<Ink>,
    pub height: i32,
}

pub struct Builder<'a> {
    pub parent: HWND,
    pub dpi: u32,
    pub width: i32,
    pub fonts: &'a Fonts,
    pub pictures: &'a Pictures,
    pub schemas: &'a [SettingSchema],
    pub store: &'a mut Store,
    pub lists: &'a Lists,
    pub shortcuts: Saved,
    /// The main volume in percent, and whether it is off.
    pub volume: Option<(i64, bool)>,
    pub measure: Canvas,
    pub page: Page,
    pub y: i32,
}

/// On the button of a shortcut that waits for its new keys.
pub const PRESS_KEYS: &str = "Press the new keys";

/// What stands at the end of a row.
struct End {
    act: Act,
    face: Face,
    label: String,
    on: bool,
    width: i32,
}

/// `Clipboard: shortcut` is Shortcut on the Clipboard card.
pub fn short_name(key: &str) -> String {
    let name = describe(key).name;
    let name = name.split_once(": ").map_or(&*name, |(_, short)| short);
    let name = name.strip_prefix("Notifications from ").unwrap_or(name);
    let mut letters = name.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

/// A value as the page shows it.
pub fn words_for(key: &str, value: &SettingValue) -> String {
    let words = match value {
        SettingValue::String(id) if key == JARVIS_PILL_COMPANION => settings_app::pet_name(id),
        SettingValue::String(option) => {
            let schemas = settings_app::schemas();
            let choice = schemas.iter().any(|schema| {
                schema.key() == key && matches!(schema.rule(), SettingRule::Choice { .. })
            });
            if choice {
                choice_name(key, option)
            } else {
                option.clone()
            }
        }
        SettingValue::StringList(items) if items.len() > 1 => format!("{} items", items.len()),
        _ => show(key, value),
    };
    match words.char_indices().nth(40) {
        _ if words.is_empty() => "empty".into(),
        Some((end, _)) => format!("{}…", &words[..end]),
        None => words,
    }
}

/// Numbers that are easier to press than to type.
fn presets(key: &str) -> &'static [i64] {
    match key {
        "windows.power.screen" => &[5, 15, 30, 0],
        "windows.power.sleep" => &[30, 60, 120, 0],
        "windows.notifications.time" => &[5, 7, 15, 30],
        _ => &[],
    }
}

fn preset_name(key: &str, value: i64) -> String {
    match describe(key).unit {
        Unit::Minutes if value == 0 => "Never".into(),
        Unit::Minutes if value % 60 == 0 => format!("{} h", value / 60),
        Unit::Minutes => format!("{value} min"),
        _ => format!("{value} s"),
    }
}

/// Numbers with a feel to them get a slider: the least and the most.
pub fn slider_range(schema: &SettingSchema) -> Option<(i64, i64)> {
    let own = schema.key().starts_with("windows.") && presets(schema.key()).is_empty();
    match schema.rule() {
        SettingRule::Integer {
            min: Some(min),
            max: Some(max),
        } if own => Some((*min, *max)),
        _ => None,
    }
}

impl Builder<'_> {
    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    fn wide(&self, words: &str, font: Font) -> i32 {
        self.measure.text_width(words, self.fonts.get(font))
    }

    fn text(&mut self, area: RECT, words: &str, font: Font, muted: bool) {
        self.page
            .inks
            .push(Ink::Text(area, words.into(), font, muted));
    }

    /// Adds a control. `area` is in the page's pixels.
    fn part(&mut self, act: Act, face: Face, label: &str, says: &str, on: bool, area: RECT) {
        let id = FIRST + self.page.parts.len() as i32;
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let hwnd = win32::button(self.parent, id, "", area.left, area.top, width, height);
        canvas::watch_mouse(hwnd);
        wheel_to_page(hwnd);
        let part = Part {
            hwnd,
            act,
            face,
            label: label.into(),
            says: says.into(),
            on,
            on_card: true,
            beside: std::ptr::null_mut(),
        };
        part.name();
        self.page.parts.push(part);
    }

    pub fn build(mut self, view: &View) -> Page {
        match view {
            View::Place(index) => {
                self.title(PLACES[*index].name);
                for card in PLACES[*index].cards {
                    self.card(card);
                }
            }
            View::Found(query) => self.found(query),
            View::Changes => {
                self.title("Everything you changed");
                let top = self.open_card("");
                self.changes(200);
                self.close_card(top);
            }
        }
        self.page.height = self.y + self.px(GAP);
        self.page
    }

    fn title(&mut self, words: &str) {
        let area = rect(self.px(4), self.y, self.width, self.px(40));
        self.text(area, words, Font::Title, false);
        self.y += self.px(56);
    }

    /// Where the card began, for `close_card`: the card goes behind its words.
    fn open_card(&mut self, title: &str) -> (i32, usize) {
        let begin = (self.y, self.page.inks.len());
        self.y += self.px(8);
        if !title.is_empty() {
            let area = rect(
                self.px(SIDE),
                self.y,
                self.width - 2 * self.px(SIDE),
                self.px(36),
            );
            self.text(area, title, Font::Head, false);
            self.y += self.px(38);
        }
        begin
    }

    fn close_card(&mut self, (top, at): (i32, usize)) {
        self.y += self.px(8);
        let area = rect(0, top, self.width, self.y - top);
        self.page.inks.insert(at, Ink::Card(area));
        self.y += self.px(GAP);
    }

    fn card(&mut self, card: &Card) {
        if card.title.is_empty() {
            match card.rows {
                [Row::Block(Block::Hello)] => self.hello(),
                _ => self.previews(),
            }
            return;
        }
        let begin = self.open_card(card.title);
        for (index, row) in card.rows.iter().enumerate() {
            let line = index > 0 && !matches!(card.rows[index - 1], Row::Block(Block::Tiles));
            match row {
                Row::Set(key) => self.setting(key, line, None),
                Row::All(start) => {
                    let schemas = self.schemas;
                    let keys = schemas.iter().map(SettingSchema::key);
                    let keys = keys.filter(|key| {
                        // The second choice of each app shares its row.
                        key.starts_with(start) && !key.ends_with(".min_severity")
                    });
                    for (number, key) in keys.enumerate() {
                        self.setting(key, line || number > 0, None);
                    }
                }
                Row::Links(links) => self.links(links, line),
                Row::Block(Block::Volume) => self.volume(line),
                Row::Block(Block::Changed) => self.changes(4),
                Row::Block(Block::Pictures) => self.pictures(),
                Row::Block(Block::Tiles) => self.tiles(),
                Row::Block(Block::Play) => {
                    let play = self.button(Act::Play, "Play", Look::Soft);
                    let hint = "On the whole screen. Any key or click ends it";
                    self.row("See it now", hint, line, vec![play]);
                }
                Row::Block(Block::Startup) => self.startup(),
                Row::Block(Block::Pets) => self.pets(),
                Row::Block(Block::NoTracking) => self.no_tracking(),
                Row::Block(Block::Senders) => self.senders(),
                Row::Block(Block::Extras) => self.extras(),
                Row::Block(Block::Clock) => self.clock(),
                Row::Block(Block::Checkup) => self.checkup(),
                Row::Block(Block::Shortcuts(group)) => self.shortcuts(*group),
                Row::Block(Block::ShortcutsBack) => self.shortcuts_back(),
                Row::Block(Block::Crashes) => self.crashes(),
                Row::Block(Block::Measure) => self.measure(),
                Row::Block(Block::WholePc) => self.whole_pc(),
                Row::Block(Block::Hello | Block::Previews) => {}
            }
        }
        self.close_card(begin);
    }

    /// The name of a row and what is at its end.
    fn row(&mut self, name: &str, hint: &str, line: bool, ends: Vec<End>) {
        let side = self.px(SIDE);
        if line {
            let area = rect(side, self.y, self.width - 2 * side, self.px(1).max(1));
            self.page.inks.push(Ink::Line(area));
        }
        let height = self.px(if hint.is_empty() { 52 } else { 60 });
        let mut right = self.width - side;
        for end in ends.into_iter().rev() {
            let high = self.px(match end.face {
                Face::Switch => 32,
                _ => 36,
            });
            let area = rect(
                right - end.width,
                self.y + (height - high) / 2,
                end.width,
                high,
            );
            // Narrator names the control after its row.
            let says = match end.act {
                Act::Undo(_) => format!("Undo {name}"),
                Act::UsualKeys(_) => format!("Reset {name}"),
                _ => name.to_owned(),
            };
            self.part(end.act, end.face, &end.label, &says, end.on, area);
            right = area.left - self.px(12);
        }
        self.names(name, hint, height, right);
        self.y += height;
    }

    fn names(&mut self, name: &str, hint: &str, height: i32, right: i32) {
        let side = self.px(SIDE);
        let width = right - side;
        if hint.is_empty() {
            self.text(rect(side, self.y, width, height), name, Font::Body, false);
        } else {
            let top = self.y + self.px(9);
            self.text(rect(side, top, width, self.px(22)), name, Font::Body, false);
            let below = rect(side, top + self.px(22), width, self.px(20));
            self.text(below, hint, Font::Small, true);
        }
    }

    fn switch(&self, act: Act, on: bool) -> End {
        End {
            act,
            face: Face::Switch,
            label: String::new(),
            on,
            width: self.px(48),
        }
    }

    fn words(&self, act: Act, label: &str) -> End {
        End {
            act,
            face: Face::Words,
            label: label.into(),
            on: false,
            width: self.wide(label, Font::Body) + self.px(24),
        }
    }

    fn button(&self, act: Act, label: &str, look: Look) -> End {
        End {
            act,
            face: Face::Button(look),
            label: label.into(),
            on: false,
            width: self.wide(label, Font::Bold) + self.px(36),
        }
    }

    fn menu(&self, key: &str, value: &SettingValue) -> End {
        let label = words_for(key, value);
        End {
            width: self.wide(&label, Font::Body) + self.px(52),
            act: Act::Menu(key.into()),
            face: Face::Menu,
            label,
            on: false,
        }
    }

    fn model(&self, slot: Slot, now: Option<(Pick, String)>) -> End {
        let label = match &now {
            Some((now, _)) => self.lists.name_of(now),
            None => slot.none().1.into(),
        };
        let logo = if now.is_some() { 28 } else { 0 };
        let width = self.wide(&label, Font::Body) + self.px(52 + logo);
        End {
            width: width.min(self.width * 3 / 5),
            act: Act::Models(slot),
            face: now.map_or(Face::Menu, |(now, engine)| Face::Model(now, engine)),
            label,
            on: false,
        }
    }

    /// One setting. `place` is where it lives, for the results of a search.
    fn setting(&mut self, key: &str, line: bool, place: Option<&str>) {
        let Some(schema) = self.schemas.iter().find(|schema| schema.key() == key) else {
            return;
        };
        let named = describe(key);
        let name = if place.is_some() {
            named.name.clone()
        } else {
            short_name(key)
        };
        let hint = place.unwrap_or(named.hint);
        if let Some(shortcut) = Shortcut::of(key) {
            return self.shortcut(shortcut, (&name, hint), line);
        }
        let value = match self.store.get(key) {
            Ok(value) => value,
            Err(_) if settings_app::prefs::pref_of(key).is_some() => {
                return self.row(&name, "Windows does not say how this is set", line, vec![]);
            }
            Err(_) => {
                let default = schema.default_value().clone();
                let again = self.words(Act::Pick(key.into(), default), "Use default");
                return self.row(&name, "Its saved value cannot be read", line, vec![again]);
            }
        };
        if key == JARVIS_PILL_COMPANION {
            let index = place_of(key).unwrap_or(0);
            let look = self.words(Act::Go(View::Place(index)), "Choose");
            return self.row(&name, hint, line, vec![look]);
        }
        match key {
            ECHO_FAVORITES => return,
            ECHO_CLIS | ECHO_ENGINES => {
                let (kind, words) = match key {
                    ECHO_CLIS => (Kind::Added, "Add a CLI"),
                    _ => (Kind::Own, "Add an engine"),
                };
                let add = self.button(Act::AddTo(kind), words, Look::Soft);
                return self.row(&name, hint, line, vec![add]);
            }
            _ => {}
        }
        if let Some(slot) = Slot::of(key) {
            let now = picked(self.store, slot);
            if key == slot.keys()[0] {
                let now = now.map(|now| {
                    let engine = engine_name(self.store, &now);
                    (now, engine)
                });
                let hint = match &now {
                    Some((_, engine)) => format!("{hint}, with {engine}"),
                    None => hint.into(),
                };
                let end = self.model(slot, now);
                return self.row(&name, &hint, line, vec![end]);
            }
            // Only for an engine that did not list the model itself.
            let typed = |now: Pick| {
                let models = self.lists.of(&now.engine, &now.address);
                has_address(&now.engine) && models.iter().all(|model| model.id != now.model)
            };
            if !now.is_some_and(typed) {
                return;
            }
        }
        match (schema.rule(), &value) {
            (SettingRule::Boolean, SettingValue::Bool(on)) => {
                let mut ends = vec![self.switch(Act::Switch(key.into()), *on)];
                let second = key.replace(".enabled", ".min_severity");
                if key.starts_with("notifications.source.") && second != key {
                    if let Ok(least) = self.store.get(&second) {
                        ends.insert(0, self.menu(&second, &least));
                    }
                }
                self.row(&name, hint, line, ends);
            }
            (SettingRule::Choice { options }, SettingValue::String(now)) => {
                let choices: Vec<(String, SettingValue)> = options
                    .iter()
                    .map(|option| (choice_name(key, option), option.clone().into()))
                    .collect();
                let now = SettingValue::from(now.clone());
                self.choices(key, (&name, hint), line, &choices, &now);
            }
            (SettingRule::Integer { .. }, SettingValue::Integer(now)) => {
                if let Some(range) = slider_range(schema) {
                    return self.slider((&name, hint), line, Act::Slide(key.into()), range, *now);
                }
                let mut numbers = presets(key).to_vec();
                if numbers.is_empty() {
                    return self.edit(key, (&name, hint), line, &show(key, &value));
                }
                if !numbers.contains(now) {
                    numbers.insert(0, *now);
                }
                let choices: Vec<(String, SettingValue)> = numbers
                    .iter()
                    .map(|number| (preset_name(key, *number), (*number).into()))
                    .collect();
                self.choices(key, (&name, hint), line, &choices, &value);
            }
            _ => self.edit(key, (&name, hint), line, &show(key, &value)),
        }
    }

    fn shortcuts(&mut self, group: Group) {
        let all = Shortcut::ALL.map(Shortcut::about).into_iter();
        for (index, about) in all.filter(|about| about.group == group).enumerate() {
            self.setting(about.key, index > 0, None);
        }
    }

    fn shortcut(&mut self, shortcut: Shortcut, (name, hint): (&str, &str), line: bool) {
        let now = self.shortcuts.keys(shortcut);
        let twice = self.shortcuts.clash(shortcut, now);
        let hint = match twice {
            Some(other) => format!("{} has the same keys", other.about().name),
            None => hint.into(),
        };
        let mut keys = self.button(Act::Keys(shortcut), &now.to_string(), Look::Soft);
        // All of them as wide as what a button says while it waits.
        let room = self.wide(PRESS_KEYS, Font::Bold) + self.px(36);
        keys.width = keys.width.max(room);
        let mut ends = vec![keys];
        if now != shortcut.default_keys() {
            ends.insert(0, self.words(Act::UsualKeys(shortcut), "Reset"));
        }
        self.row(name, &hint, line, ends);
    }

    fn shortcuts_back(&mut self) {
        let mut all = Shortcut::ALL.into_iter();
        let changed = self.shortcuts.windows_key().is_some()
            || all.any(|it| self.shortcuts.keys(it) != it.default_keys());
        let (hint, ends) = if changed {
            let back = self.button(Act::AllUsualKeys, "Put all back", Look::Soft);
            ("The keys LyfeOS came with", vec![back])
        } else {
            ("They are all the ones LyfeOS came with", vec![])
        };
        self.row("Every shortcut", hint, false, ends);
    }

    /// Beside each other while they fit, otherwise in a menu.
    fn choices(
        &mut self,
        key: &str,
        (name, hint): (&str, &str),
        line: bool,
        choices: &[(String, SettingValue)],
        now: &SettingValue,
    ) {
        let widths: Vec<i32> = choices
            .iter()
            .map(|(label, _)| self.wide(label, Font::Bold) + self.px(28))
            .collect();
        let pad = self.px(4);
        let whole = widths.iter().sum::<i32>() + 2 * pad;
        if whole > self.width * 11 / 20 {
            let menu = self.menu(key, now);
            return self.row(name, hint, line, vec![menu]);
        }
        let top = self.y;
        self.row(name, hint, line, vec![]);
        let track = rect(
            self.width - self.px(SIDE) - whole,
            top + (self.y - top - self.px(36)) / 2,
            whole,
            self.px(36),
        );
        self.page.inks.push(Ink::Track(track));
        let mut left = track.left + pad;
        for ((label, value), width) in choices.iter().zip(widths) {
            let area = rect(left, track.top + pad, width, self.px(28));
            let act = Act::Pick(key.into(), value.clone());
            self.part(act, Face::Segment, label, name, value == now, area);
            left += width;
        }
    }

    fn slider(
        &mut self,
        (name, hint): (&str, &str),
        line: bool,
        act: Act,
        (min, max): (i64, i64),
        now: i64,
    ) {
        let top = self.y;
        self.row(name, hint, line, vec![]);
        let height = self.y - top;
        let (beside, width) = (self.px(48), self.px(220).min(self.width / 3));
        let right = self.width - self.px(SIDE);
        let area = rect(
            right - beside,
            top + (height - self.px(24)) / 2,
            beside,
            self.px(24),
        );
        let label = win32::static_control(
            self.parent,
            0,
            &slider_words(&act, now),
            area.left,
            area.top,
            beside,
            self.px(24),
        );
        const SS_RIGHT: isize = 2;
        unsafe {
            let style = ui::GetWindowLongPtrW(label, ui::GWL_STYLE);
            ui::SetWindowLongPtrW(label, ui::GWL_STYLE, style | SS_RIGHT);
        }
        win32::set_font(label, self.fonts.get(Font::Body));
        let id = FIRST + self.page.parts.len() as i32;
        let hwnd = win32::control(
            self.parent,
            id,
            "msctls_trackbar32",
            name,
            ui::WS_CHILD | ui::WS_VISIBLE | ui::WS_TABSTOP | controls::TBS_NOTICKS,
            area.left - width - self.px(4),
            top + (height - self.px(32)) / 2,
            width,
            self.px(32),
        );
        wheel_to_page(hwnd);
        unsafe {
            ui::SendMessageW(hwnd, controls::TBM_SETRANGEMIN, 0, min as isize);
            ui::SendMessageW(hwnd, controls::TBM_SETRANGEMAX, 0, max as isize);
            ui::SendMessageW(
                hwnd,
                controls::TBM_SETPAGESIZE,
                0,
                ((max - min) / 10).max(1) as isize,
            );
            ui::SendMessageW(hwnd, controls::TBM_SETPOS, 1, now as isize);
        }
        self.page.parts.push(Part {
            hwnd,
            act,
            face: Face::Words,
            label: String::new(),
            says: name.into(),
            on: false,
            on_card: true,
            beside: label,
        });
    }

    fn edit(&mut self, key: &str, (name, hint): (&str, &str), line: bool, value: &str) {
        self.field(Act::Edit(key.into()), (name, hint), line, value);
    }

    fn field(&mut self, act: Act, (name, hint): (&str, &str), line: bool, value: &str) {
        let top = self.y;
        let width = self.px(260).min(self.width * 2 / 5);
        let left = self.width - self.px(SIDE) - width;
        let side = self.px(SIDE);
        if line {
            let area = rect(side, self.y, self.width - 2 * side, self.px(1).max(1));
            self.page.inks.push(Ink::Line(area));
        }
        let height = self.px(if hint.is_empty() { 56 } else { 60 });
        // The label comes just before the box, so Narrator reads it as its name.
        let label = win32::static_control(self.parent, 0, name, 0, 0, 0, 0);
        unsafe { ui::ShowWindow(label, ui::SW_HIDE) };
        let id = FIRST + self.page.parts.len() as i32;
        let (at, high) = (top + (height - self.px(38)) / 2, self.px(38));
        let hwnd = win32::edit(self.parent, id, value, left, at, width, high, false, false);
        win32::field_on_card(hwnd);
        win32::set_font(hwnd, self.fonts.get(Font::Body));
        wheel_to_page(hwnd);
        self.page.parts.push(Part {
            hwnd,
            act,
            face: Face::Words,
            label: value.into(),
            says: name.into(),
            on: false,
            on_card: true,
            beside: std::ptr::null_mut(),
        });
        self.names(name, hint, height, left - self.px(12));
        self.y += height;
    }

    /// Pages of Windows Settings, as many beside each other as fit.
    fn links(&mut self, links: &[&'static str], line: bool) {
        let side = self.px(SIDE);
        if line {
            let area = rect(side, self.y, self.width - 2 * side, self.px(1).max(1));
            self.page.inks.push(Ink::Line(area));
        }
        self.y += self.px(if line { 12 } else { 4 });
        let (mut left, height, gap) = (side, self.px(36), self.px(8));
        for link in links {
            let Some(page) = PAGES.iter().find(|page| page.address == *link) else {
                continue;
            };
            let width = self.wide(page.name, Font::Body) + self.px(46);
            if left > side && left + width > self.width - side {
                left = side;
                self.y += height + gap;
            }
            let area = rect(left, self.y, width, height);
            let says = "Windows Settings";
            self.part(
                Act::Link(page.address),
                Face::Link,
                page.name,
                says,
                false,
                area,
            );
            left += width + gap;
        }
        self.y += height + self.px(8);
    }

    fn volume(&mut self, line: bool) {
        match self.volume {
            Some((percent, muted)) => {
                let hint = if muted { "It is muted" } else { "" };
                self.slider(("Volume", hint), line, Act::Volume, (0, 100), percent);
            }
            None => self.row(
                "Volume",
                "Windows has no speakers or headphones now",
                line,
                vec![],
            ),
        }
    }

    fn hello(&mut self) {
        let width = self.px(270).min(self.width * 2 / 5);
        let height = width * 9 / 16 + self.px(6);
        let top = self.y;
        self.page
            .inks
            .push(Ink::Desktop(rect(0, top, width, height)));
        let left = width + self.px(24);
        let room = self.width - left;
        let (_, minute, _) = win32::wall_clock();
        let part = match minute / 60 {
            5..12 => "Good morning",
            12..18 => "Good afternoon",
            _ => "Good evening",
        };
        let hello = match super::frame::first_name() {
            Some(name) => format!("{part}, {name}"),
            None => part.to_owned(),
        };
        let mut y = top + (height - self.px(122)) / 2;
        self.text(rect(left, y, room, self.px(34)), &hello, Font::Title, false);
        y += self.px(38);
        let words = super::frame::evening(self.store).map_or_else(
            || "Whatever you change here, you can change back.".to_owned(),
            |(from, until)| {
                let clock = |minute: i64| format!("{}:{:02}", minute / 60, minute % 60);
                format!(
                    "Windows turns dark at {} and light at {}.",
                    clock(from),
                    clock(until)
                )
            },
        );
        self.text(rect(left, y, room, self.px(24)), &words, Font::Body, true);
        y += self.px(48);
        let mut x = left;
        for (act, label, look) in [
            (Act::Go(View::Place(1)), "Change wallpaper", Look::Primary),
            (Act::Link("about"), "About this PC", Look::Soft),
        ] {
            let end = self.button(act, label, look);
            self.part(
                end.act,
                end.face,
                label,
                "",
                false,
                rect(x, y, end.width, self.px(38)),
            );
            self.page.parts.last_mut().expect("just added").on_card = false;
            x += end.width + self.px(10);
        }
        self.y = top + height + self.px(GAP + 4);
    }

    /// What was changed and can go back, newest first. A setting that changed
    /// twice shows its last change only.
    fn changes(&mut self, most: usize) {
        let mut seen = std::collections::HashSet::new();
        let changes: Vec<_> = self
            .store
            .open_changes()
            .filter(|change| seen.insert(change.key.clone()))
            // Windows kept these as they were.
            .filter(|change| change.previous_value != change.actual_value)
            .take(most)
            .cloned()
            .collect();
        if changes.is_empty() {
            let hint = "What you change here shows up with an Undo";
            return self.row("Nothing yet", hint, false, vec![]);
        }
        let any = changes.len();
        for (index, change) in changes.into_iter().enumerate() {
            let from = words_for(&change.key, &change.previous_value);
            let to = words_for(&change.key, &change.actual_value);
            let undo = self.words(Act::Undo(change.id), "Undo");
            let name = describe(&change.key).name;
            self.row(
                &name,
                &format!("Was {from}, now {to}"),
                index > 0,
                vec![undo],
            );
        }
        if any == most && most < 100 {
            let all = self.words(Act::Go(View::Changes), "See all");
            self.row("", "", true, vec![all]);
        }
    }

    fn previews(&mut self) {
        let gap = self.px(GAP);
        let width = (self.width - gap) / 2;
        let height = width * 9 / 16 + self.px(6);
        let own = |lock| self.pictures.caption(lock);
        let captions = [own(false), own(true)];
        for (index, (title, caption)) in (0..).zip(["Desktop", "Lock screen"].iter().zip(captions))
        {
            let area = rect(index * (width + gap), self.y, width, height);
            let ink = if index == 0 {
                Ink::Desktop(area)
            } else {
                Ink::Lock(area)
            };
            self.page.inks.push(ink);
            let left = area.left + self.px(4);
            let line = rect(left, area.bottom + self.px(8), width, self.px(22));
            self.text(line, title, Font::Bold, false);
            let below = rect(left, line.bottom, width, self.px(20));
            self.text(below, &caption, Font::Small, true);
        }
        self.y += height + self.px(50 + GAP);
    }

    fn pictures(&mut self) {
        let (side, gap) = (self.px(SIDE), self.px(10));
        let room = self.width - 2 * side;
        let columns = if self.width > self.px(560) { 6 } else { 4 };
        let width = (room - (columns - 1) * gap) / columns;
        let height = width * 9 / 16;
        let count = self.pictures.all.len();
        for index in 0..=count {
            let (column, row) = (index as i32 % columns, index as i32 / columns);
            let left = side + column * (width + gap);
            let area = rect(left, self.y + row * (height + gap), width, height);
            if let Some(shown) = self.pictures.all.get(index) {
                let name = shown.picture.name.clone();
                let on = self.pictures.chosen == Some(index);
                self.part(
                    Act::Picture(index),
                    Face::Picture(index),
                    &name,
                    "Picture",
                    on,
                    area,
                );
            } else {
                self.part(Act::MyPicture, Face::Plus, "My own", "", false, area);
            }
        }
        let rows = count as i32 / columns + 1;
        self.y += rows * (height + gap) + self.px(6);
        let mut x = side;
        for (act, label, look) in [
            (Act::Desktop, "Use on desktop", Look::Primary),
            (Act::Lock, "Use on lock screen", Look::Soft),
        ] {
            let end = self.button(act, label, look);
            self.part(
                end.act,
                end.face,
                label,
                "",
                false,
                rect(x, self.y, end.width, self.px(38)),
            );
            x += end.width + gap;
        }
        let back = self.words(Act::PutBack, "Put mine back");
        let area = rect(
            self.width - side - back.width,
            self.y,
            back.width,
            self.px(38),
        );
        self.part(back.act, back.face, &back.label, "", false, area);
        self.y += self.px(46);
    }

    /// Reads the two settings behind the tiles: 0 light, 1 dark, 2 by itself.
    pub fn mode(store: &mut Store) -> usize {
        let is = |store: &mut Store, key: &str, word: &str| {
            store
                .get(key)
                .is_ok_and(|value| value.as_str() == Some(word))
        };
        if !is(store, DARK_WHEN, "off") {
            2
        } else {
            usize::from(is(store, "windows.look.mode", "Dark"))
        }
    }

    fn tiles(&mut self) {
        let (side, gap) = (self.px(SIDE), self.px(12));
        let width = (self.width - 2 * side - 2 * gap) / 3;
        let now = Self::mode(self.store);
        let hours = self
            .store
            .get(DARK_WHEN)
            .is_ok_and(|when| when.as_str() == Some("hours"));
        let third = if hours {
            "Dark at night"
        } else {
            "Dark at sunset"
        };
        for (index, label) in ["Light", "Dark", third].into_iter().enumerate() {
            let area = rect(
                side + index as i32 * (width + gap),
                self.y,
                width,
                self.px(68),
            );
            self.part(
                Act::Tile(index),
                Face::Tile(index),
                label,
                "",
                index == now,
                area,
            );
        }
        self.y += self.px(80);
    }

    fn startup(&mut self) {
        let apps = system::startup_apps();
        if apps.is_empty() {
            let hint = "Apps that ask to open by themselves show up here";
            self.row("Nothing opens by itself", hint, false, vec![]);
        }
        for (index, app) in apps.into_iter().enumerate() {
            let hint = match app.from {
                From::Mine | From::MyFolder => "",
                From::Store => "From the Store",
                _ => "For everyone on this PC. Windows asks for permission",
            };
            let (name, on) = (app.name.clone(), app.on);
            let end = self.switch(Act::Startup(app), on);
            self.row(&name, hint, index > 0, vec![end]);
        }
    }

    fn pets(&mut self) {
        let now = self.store.get(JARVIS_PILL_COMPANION).ok();
        let (side, gap) = (self.px(SIDE), self.px(8));
        let columns = if self.width > self.px(560) { 6 } else { 4 };
        let width = (self.width - 2 * side - (columns - 1) * gap) / columns;
        let height = self.px(86);
        let ids = settings_app::choices(self.store);
        for (index, id) in (0..).zip(&ids) {
            let (column, row) = (index % columns, index / columns);
            let area = rect(
                side + column * (width + gap),
                self.y + row * (height + gap),
                width,
                height,
            );
            let pet = pets::find(id);
            let name = pet.as_ref().map_or("Nobody".into(), |pet| pet.name.clone());
            let short = name.split(' ').next().unwrap_or_default().to_owned();
            let on = now.as_ref().and_then(SettingValue::as_str) == Some(id);
            self.part(
                Act::Pet(id.clone()),
                Face::Pet(pet),
                &short,
                &name,
                on,
                area,
            );
        }
        let rows = (ids.len() as i32 + columns - 1) / columns;
        self.y += rows * (height + gap) + self.px(4);
        let words = ("Add a pet", "Paste a code from the pet maker in Tern");
        self.field(Act::Adopt, words, true, "");
    }

    fn no_tracking(&mut self) {
        let any = PREFS.iter().any(|pref| {
            is_tracking(pref.key)
                && matches!(self.store.get(pref.key), Ok(SettingValue::Bool(true)))
        });
        if any || !system::senders_on().is_empty() {
            let off = self.button(Act::NoTracking, "Turn all off", Look::Primary);
            let hint = "And all adverts, and AI that looks. Windows asks for permission once";
            self.row("Stop Windows from following me", hint, false, vec![off]);
        } else {
            let hint = "Windows can turn some back on when it updates";
            self.row("Tracking and adverts are off", hint, false, vec![]);
        }
    }

    fn senders(&mut self) {
        let on = system::senders_on();
        for (index, sender) in SENDERS.iter().enumerate() {
            let is_on = on.iter().any(|known| known.id == sender.id);
            let end = self.switch(Act::Sender(index), is_on);
            self.row(sender.name, sender.hint, index > 0, vec![end]);
        }
    }

    /// The steps only show to those who turned it on, or still have Windhawk.
    fn clock(&mut self) {
        let on = system::clock_opens_calendar();
        let end = self.switch(Act::Clock, on);
        let hint = "Risky: can break the taskbar, or get a game account banned";
        self.row("Open my Calendar from the clock", hint, false, vec![end]);
        let here = system::windhawk().is_some();
        if on {
            let (act, label, hint) = if here {
                (Act::OpenWindhawk, "Open", "It is on this PC")
            } else {
                let hint = "Free. Close your games first";
                (Act::GetWindhawk, "Install", hint)
            };
            let end = self.words(act, label);
            self.row("1. Windhawk", hint, true, vec![end]);
            let end = self.words(Act::OnlyExplorer, "Show me how");
            let hint = "Do this before you play";
            self.row("2. Keep Windhawk out of games", hint, true, vec![end]);
            let end = self.words(Act::CopyAddOn, "Copy it");
            let hint = "Then paste it in Windhawk";
            self.row("3. Add the clock", hint, true, vec![end]);
        }
        if here {
            let end = self.words(Act::RemoveWindhawk, "Remove");
            let hint = "Brings the taskbar back as Windows made it";
            self.row("Remove Windhawk", hint, true, vec![end]);
        }
    }

    /// Read again each time the page opens. Nothing here changes the PC.
    fn checkup(&mut self) {
        let memory = checkup::memory(&system::memory_sticks());
        self.row(&memory.name, &memory.hint, false, vec![]);
        for (name, now, best) in system::screens() {
            let screen = checkup::screen(&name, now, best);
            let ends = if screen.good {
                vec![]
            } else {
                vec![self.words(Act::Link("display-advanced"), "Change")]
            };
            self.row(&screen.name, &screen.hint, true, ends);
        }
        if let Some(on) = system::plans_itself() {
            let name = if on {
                "The graphics card plans its own work"
            } else {
                "The processor plans the graphics card's work"
            };
            let hint = "Windows calls it GPU scheduling (HAGS). Most games run the same";
            let end = self.words(Act::Link("display-advancedgraphics"), "Change");
            self.row(name, hint, true, vec![end]);
        }
        if let Some(driver) = system::radeon() {
            let end = self.words(Act::AmdPage, "Open AMD's page");
            self.row(&driver.name, &driver.hint, true, vec![end]);
        }
    }

    fn crashes(&mut self) {
        let found = system::troubles();
        for (index, line) in checkup::crashes(found.as_ref(), system::today())
            .iter()
            .enumerate()
        {
            self.row(&line.name, &line.hint, index > 0, vec![]);
        }
    }

    fn measure(&mut self) {
        let runs = system::runs_file().map_or(Runs::default(), |file| Runs::load(&file));
        let say = |run: Option<_>, or: &str| run.map_or(or.to_owned(), |run| format!("{run}"));
        let first = say(runs.before, "Play the same minute of a game each time");
        let end = self.button(Act::Measure(false), "Measure", Look::Soft);
        self.row("1. Before the change", &first, false, vec![end]);
        if runs.before.is_some() {
            let second = say(runs.after, "Change one thing, then play that minute again");
            let end = self.button(Act::Measure(true), "Measure", Look::Soft);
            self.row("2. After the change", &second, true, vec![end]);
        }
        if let Some(verdict) = runs.verdict() {
            self.row(&verdict.name, &verdict.hint, true, vec![]);
        }
    }

    /// Those that this PC has.
    fn whole_pc(&mut self) {
        for whole in whole_pc::ALL {
            if let Some(on) = system::whole_is_on(whole) {
                let end = self.switch(Act::Whole(whole), on);
                self.row(whole.name(), whole.hint(), true, vec![end]);
            }
        }
    }

    /// Those on this PC first.
    fn extras(&mut self) {
        let mut all: Vec<_> = EXTRAS
            .iter()
            .enumerate()
            .map(|(index, extra)| (index, extra, system::has_app(extra.family)))
            .collect();
        all.sort_by_key(|(_, _, here)| !here);
        let going = all.iter().filter(|(_, e, here)| *here && !e.optional);
        let going = going.count();
        if going > 1 {
            let remove = self.button(Act::RemoveAll, "Remove all", Look::Primary);
            let name = format!("{going} extras you may never need");
            let hint = "Outlook and Weather stay unless you remove them below";
            self.row(&name, hint, false, vec![remove]);
        }
        let (edge, _) = system::browsers();
        let (end, hint) = if edge {
            let hint = "Opens Windows' list of apps, where you can uninstall it";
            (self.words(Act::RemoveEdge, "Remove"), hint)
        } else {
            (self.words(Act::GetEdge, "Get it"), "Not on this PC")
        };
        self.row("Microsoft Edge", hint, going > 1, vec![end]);
        for (index, extra, here) in all {
            let (end, hint) = if here {
                (self.words(Act::Remove(index), "Remove"), extra.hint)
            } else {
                let back = self.words(Act::GetBack(index), "Get it");
                (back, "Not on this PC")
            };
            self.row(extra.name, hint, true, vec![end]);
        }
    }

    fn found(&mut self, query: &str) {
        let schemas = self.schemas;
        let found = search(query, schemas);
        let spots = spots(query);
        if found.is_empty() && spots.is_empty() {
            let area = rect(0, self.px(40), self.width, self.px(280));
            let hint = "Try another word, such as sound or clipboard.";
            self.page
                .inks
                .push(Ink::Empty(area, "Nothing found".into(), hint.into()));
            self.y = area.bottom;
            return;
        }
        self.title(&format!("Results for “{}”", query.trim()));
        if !spots.is_empty() {
            let begin = self.open_card("In this app");
            for (index, (name, place)) in spots.into_iter().enumerate() {
                let show = self.words(Act::Go(View::Place(place)), "Show");
                self.row(name, PLACES[place].name, index > 0, vec![show]);
            }
            self.close_card(begin);
        }
        let mut settings = found.iter().filter_map(|found| match found {
            Found::Setting(schema) => Some(schema.key()),
            Found::Page(_) => None,
        });
        let first: Vec<&str> = settings.by_ref().take(MOST_FOUND).collect();
        if !first.is_empty() {
            let begin = self.open_card("Settings");
            for (index, key) in first.iter().enumerate() {
                let place = place_of(key).map_or("", |place| PLACES[place].name);
                self.setting(key, index > 0, Some(place));
            }
            let more = settings.count();
            if more > 0 {
                let words = format!("And {more} more. Another word narrows it down");
                self.row(&words, "", true, vec![]);
            }
            self.close_card(begin);
        }
        let pages: Vec<&'static str> = found
            .iter()
            .filter_map(|found| match found {
                Found::Page(page) => Some(page.address),
                Found::Setting(_) => None,
            })
            .take(MOST_FOUND * 2)
            .collect();
        if !pages.is_empty() {
            let begin = self.open_card("In Windows Settings");
            self.links(&pages, false);
            self.close_card(begin);
        }
    }
}

pub fn slider_words(act: &Act, value: i64) -> String {
    match act {
        Act::Volume => format!("{value}%"),
        _ => value.to_string(),
    }
}

impl Part {
    /// The control's own text, which only Narrator reads.
    pub fn name(&self) {
        let state = match self.face {
            Face::Switch if self.on => ", on",
            Face::Switch => ", off",
            Face::Segment | Face::Tile(_) | Face::Pet(_) | Face::Picture(_) if self.on => {
                ", chosen"
            }
            _ => "",
        };
        let words = match (&*self.says, &*self.label) {
            ("", label) => format!("{label}{state}"),
            (says, "") => format!("{says}{state}"),
            // `Undo File name endings` already says it all.
            (says, "Undo" | "Reset") => says.to_owned(),
            (says, label) => format!("{says}: {label}{state}"),
        };
        let words = wide(&words);
        unsafe { ui::SetWindowTextW(self.hwnd, words.as_ptr()) };
    }
}
