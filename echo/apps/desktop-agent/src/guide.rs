//! "Walk me through changing the wallpaper", "circle the Save button" and
//! "what does the Export button do": Echo points and explains, and the person
//! does it. Nothing here ever clicks or types.

use crate::phrases::{after, spoken, without_article};
use crate::risk::{field_name, hit, risky};
use crate::uia::{find_expected, normalize, ElementExpectation, UiaMatch};
use freefall_lines::commands::element_name;
use freefall_lines::elements::ElementTable;
use freefall_lines::Command;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// The longest a step waits for the person.
pub(crate) const STEP_WAITS: Duration = Duration::from_secs(600);
/// Echo's client takes a drawing away after 30 s at most.
pub(crate) const REDRAW: Duration = Duration::from_secs(25);
/// How long a ring stays when there is nothing to do with it.
pub(crate) const STAYS_MS: u64 = 15_000;
/// The window needs a moment to show what a click did.
pub(crate) const SETTLES: Duration = Duration::from_millis(900);
/// Something small moves on many screens, a clock for example.
const NEWS: usize = 3;

pub(crate) const CANNOT: &str =
    "I can only point at things when Echo sees the whole screen. Turn Background off and ask again.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// One step after the other, each done by the person.
    Walk,
    /// Only shows where something is.
    Point,
    /// Shows it and says what it does.
    Explain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub kind: Kind,
    /// The task, or the name of the thing.
    pub what: String,
    pub french: bool,
}

impl Request {
    /// What the planner gets. Its click is drawn, never made.
    pub fn task(&self) -> String {
        match self.kind {
            Kind::Walk => self.what.clone(),
            _ => format!("click {}", self.what),
        }
    }

    pub fn question(&self) -> String {
        let name = &self.what;
        match self.french {
            true => format!("À quoi sert « {name} » dans cette fenêtre ? Une phrase courte en français. Réponse : done \"Ça sert à ...\""),
            false => format!("What does \"{name}\" do in this window? One short sentence. Reply: done \"It lets you ...\""),
        }
    }
}

const WALK: &[&str] = &[
    "walk me through ",
    "guide me through ",
    "take me through ",
    "give me a walkthrough of ",
    "give me a walkthrough on ",
    "give me a walkthrough for ",
    "walkthrough of ",
    "walkthrough for ",
    "show me step by step how to ",
    "show me step by step ",
    "guide me to ",
];
const WALK_FR: &[&str] = &[
    "guide-moi étape par étape pour ",
    "guide-moi pas à pas pour ",
    "guide-moi pour ",
    "guide moi pour ",
    "guide-moi dans ",
    "accompagne-moi pour ",
    "montre-moi étape par étape comment ",
    "montre-moi pas à pas comment ",
];
const SHOW_HOW: &[&str] = &["show me how to ", "show me how i "];
const SHOW_HOW_FR: &[&str] = &["montre-moi comment ", "montre moi comment "];
const STEPS: &[&str] = &[
    " step by step",
    " on my screen",
    " on the screen",
    " on screen",
];
const STEPS_FR: &[&str] = &[
    " étape par étape",
    " pas à pas",
    " à l'écran",
    " sur mon écran",
    " sur l'écran",
];

const POINT: &[&str] = &[
    "circle ",
    "highlight ",
    "point at ",
    "point to ",
    "point out ",
];
const POINT_FR: &[&str] = &["entoure ", "surligne ", "pointe vers ", "pointe sur "];
const WHERE: &[&str] = &["where is ", "where's ", "show me where "];
const WHERE_FR: &[&str] = &[
    "où est ",
    "où se trouve ",
    "montre-moi où est ",
    "montre-moi où se trouve ",
];

/// Words for things in a window, so a question about the world stays with
/// JARVIS: "where is the Export button", not "where is Lyon".
const THINGS: &[&str] = &[
    " button",
    " icon",
    " menu",
    " tab",
    " field",
    " box",
    " checkbox",
    " switch",
    " slider",
    " link",
    " option",
];
const THINGS_FR: &[&str] = &[
    "bouton ", "icône ", "menu ", "onglet ", "champ ", "case ", "lien ", "option ",
];

/// The name of the thing without "the" and "button", and whether they said
/// that it is something in a window.
fn thing(text: &str) -> (String, bool) {
    let mut name = text.trim();
    for end in STEPS.iter().chain(STEPS_FR) {
        name = name.strip_suffix(end).unwrap_or(name);
    }
    let on_screen = name != text.trim();
    let name = without_article(name);
    let name = name.strip_prefix("l'").unwrap_or(name);
    if let Some(rest) = after(name, THINGS_FR) {
        return (bare(rest), true);
    }
    match THINGS.iter().find_map(|end| name.strip_suffix(end)) {
        Some(rest) => (bare(rest), true),
        None => (bare(name), on_screen),
    }
}

fn bare(name: &str) -> String {
    name.trim_matches(|c: char| c.is_whitespace() || "\"'“”«»".contains(c))
        .to_string()
}

/// "This one" needs a finger on the screen, which Echo cannot see.
fn is_name(name: &str) -> bool {
    let first = name.split(' ').next().unwrap_or_default();
    !name.is_empty() && !["this", "that", "it", "ce", "cette", "cet", "ça"].contains(&first)
}

/// What the person asks to be shown, once it is clear that they talk to Echo.
pub(crate) fn request(text: &str) -> Option<Request> {
    let (mut request, _) = find(text)?;
    // "Bob" and "Paris" keep their capitals.
    let lower = text.to_lowercase();
    let written = lower
        .find(&request.what)
        .filter(|_| lower.len() == text.len())
        .and_then(|at| text.get(at..at + request.what.len()));
    if let Some(written) = written {
        request.what = written.to_string();
    }
    Some(request)
}

/// True for words that can only mean the screen, also without "Echo" first.
pub(crate) fn is_clear(text: &str) -> bool {
    find(text).is_some_and(|(_, clear)| clear)
}

fn find(text: &str) -> Option<(Request, bool)> {
    let said = spoken(text);
    let ask = |kind, what: String, french, clear| {
        let request = Request { kind, what, french };
        is_name(&request.what).then_some((request, clear))
    };
    for (starts, french) in [(WALK, false), (WALK_FR, true)] {
        if let Some(rest) = after(&said, starts) {
            let rest = after(rest, &["how to ", "how i ", "the steps to "]).unwrap_or(rest);
            return ask(Kind::Walk, without_steps(rest).0, french, true);
        }
    }
    for (starts, french) in [(SHOW_HOW, false), (SHOW_HOW_FR, true)] {
        if let Some(rest) = after(&said, starts) {
            let (what, steps) = without_steps(rest);
            return ask(Kind::Walk, what, french, steps);
        }
    }
    for (starts, french) in [(POINT, false), (POINT_FR, true)] {
        if let Some(rest) = after(&said, starts) {
            let named = without_article(rest) != rest;
            let (what, sure) = thing(rest);
            return ask(Kind::Point, what, french, sure || named);
        }
    }
    for (starts, french) in [(WHERE, false), (WHERE_FR, true)] {
        if let Some(rest) = after(&said, starts) {
            let (what, sure) = thing(rest.strip_suffix(" is").unwrap_or(rest));
            return ask(Kind::Point, what, french, sure);
        }
    }
    let about = said
        .strip_prefix("what does ")
        .and_then(|rest| rest.strip_suffix(" do"))
        .or_else(|| {
            after(&said, &["what is ", "what's "]).and_then(|rest| rest.strip_suffix(" for"))
        })
        .map(|name| (name, false))
        .or_else(|| after(&said, &["what is ", "what's ", "explain "]).map(|name| (name, false)))
        .or_else(|| {
            let starts = &[
                "à quoi sert ",
                "que fait ",
                "qu'est-ce que fait ",
                "c'est quoi ",
                "explique-moi ",
                "explique ",
            ];
            after(&said, starts).map(|name| (name, true))
        })?;
    let (what, sure) = thing(about.0);
    // Everything else like this is a question for JARVIS.
    sure.then(|| ask(Kind::Explain, what, about.1, true))?
}

fn without_steps(text: &str) -> (String, bool) {
    let cut = STEPS
        .iter()
        .chain(STEPS_FR)
        .find_map(|end| text.strip_suffix(end));
    (bare(cut.unwrap_or(text)), cut.is_some())
}

/// Next to "continue", what a person says when a step is done.
pub(crate) fn is_next(said: &str) -> bool {
    matches!(
        said,
        "next"
            | "next step"
            | "next one"
            | "what's next"
            | "what next"
            | "done"
            | "ok done"
            | "i did it"
            | "i did that"
            | "ok next"
            | "suivant"
            | "étape suivante"
            | "la suite"
            | "c'est fait"
            | "c'est bon"
            | "fait"
            | "et après"
    )
}

/// The place of something in the frame: x, y, width and height.
pub(crate) type Place = [i64; 4];

/// A step that is on the screen now.
pub(crate) struct Step {
    pub line: String,
    pub text: String,
    pub place: Option<Place>,
    expected: Option<ElementExpectation>,
    /// The words that have to stand in the field, for a step that types.
    typed: Option<String>,
    window: String,
    items: HashSet<String>,
    /// The line of the thing itself, which often changes: "Night light, off".
    own: Option<String>,
    pub since: Instant,
    pub drawn: Instant,
}

pub(crate) struct Guide {
    pub request: Request,
    pub number: usize,
    pub step: Option<Step>,
    /// The person did the step: when to look what comes next.
    pub next_at: Option<Instant>,
    /// It drew the ring, and now it asks what the thing does.
    pub asked: Option<Option<Place>>,
}

impl Guide {
    pub fn new(request: Request) -> Self {
        Self {
            request,
            number: 0,
            step: None,
            next_at: None,
            asked: None,
        }
    }
}

/// Lines that a guide draws instead of running them.
pub(crate) fn is_step(command: &Command) -> bool {
    let verb = command.verb.as_str();
    !matches!(
        verb,
        "say" | "done" | "note" | "task" | "wait" | "inspect" | "ink"
    ) && !freefall_lines::draw::is_any_draw_verb(verb)
}

/// The element that a line is about.
pub(crate) fn element<'a>(
    command: &'a Command,
    table: Option<&'a ElementTable>,
) -> Option<&'a Map<String, Value>> {
    if let Some(element) = command.args.get("element").and_then(Value::as_object) {
        return Some(element);
    }
    let at = |key: &str| command.args.get(key).and_then(Value::as_i64);
    let point = (at("x").or(at("x1"))?, at("y").or(at("y1"))?);
    hit(table, point).first().copied()
}

pub(crate) fn place(command: &Command, element: Option<&Map<String, Value>>) -> Option<Place> {
    let side = |key: &str| element?.get(key)?.as_i64();
    if let (Some(x), Some(y), Some(w), Some(h)) = (side("x"), side("y"), side("w"), side("h")) {
        return Some([x, y, w, h]);
    }
    if command.verb == "scroll" {
        return None;
    }
    let at = |key: &str| command.args.get(key).and_then(Value::as_i64);
    let (x, y) = (at("x").or(at("x1"))?, at("y").or(at("y1"))?);
    Some([x - 20, y - 20, 40, 40])
}

/// The step in words, for the person: Click “Save”.
pub(crate) fn words(
    command: &Command,
    element: Option<&Map<String, Value>>,
    french: bool,
) -> String {
    let arg = |key: &str| command.args.get(key).and_then(Value::as_str).unwrap_or("");
    let name = element
        .map(|element| {
            match crate::risk::is_field(&freefall_lines::elements::element_role(element)) {
                true => field_name(element),
                false => element_name(&Value::Object(element.clone())),
            }
        })
        .filter(|name| !name.trim().is_empty());
    let quoted = |text: &str| match french {
        true => format!("« {text} »"),
        false => format!("“{text}”"),
    };
    let say = |english: &str, in_french: &str| if french { in_french } else { english }.to_string();
    let target = name
        .as_deref()
        .map(quoted)
        .unwrap_or_else(|| say("here", "ici"));
    let on = |text: String| match (&name, french) {
        (Some(_), true) => format!("{text} sur {target}"),
        _ => format!("{text} {target}"),
    };
    let mut text = match command.verb.as_str() {
        "click" if arg("button") == "right" => on(say("Right-click", "Faites un clic droit")),
        "click" | "el_press" | "el_focus" | "el_point" | "point_at" => on(say("Click", "Cliquez")),
        "double" => on(say("Double-click", "Double-cliquez")),
        "move" => on(say("Move the mouse", "Placez la souris")),
        "drag" => say("Drag from here", "Faites glisser depuis ici"),
        "scroll" => match command.int("dy") < 0 {
            true => say("Scroll up", "Remontez"),
            false => say("Scroll down", "Faites défiler vers le bas"),
        },
        "type" | "el_type" => {
            let typed = arg("text");
            let enter = typed.ends_with(['\n', '\r']);
            let what = quoted(typed.trim_end_matches(['\n', '\r']));
            let mut text = match (&name, french) {
                (Some(_), false) => format!("Type {what} in {target}"),
                (Some(_), true) => format!("Écrivez {what} dans {target}"),
                (None, false) => format!("Type {what}"),
                (None, true) => format!("Écrivez {what}"),
            };
            if enter {
                text += &say(", then press Enter", ", puis appuyez sur Entrée");
            }
            text
        }
        "press" | "hold" => {
            let gate = crate::gate_command(command);
            let keys = gate.keys.unwrap_or_else(|| gate.key.into_iter().collect());
            let keys: Vec<String> = keys.iter().map(|key| key_name(key, french)).collect();
            format!("{} {}", say("Press", "Appuyez sur"), keys.join(" + "))
        }
        "open" => format!("{} {}", say("Open", "Ouvrez"), arg("text")),
        _ => crate::undo::name(command),
    };
    if name.as_deref().is_some_and(risky) {
        text += "\n";
        text += &say(
            "Check it first: this may be hard to undo.",
            "Vérifiez d'abord : c'est peut-être difficile à annuler.",
        );
    }
    text
}

fn key_name(key: &str, french: bool) -> String {
    let named = match (key, french) {
        ("control" | "ctrl" | "rightcontrol", _) => "Ctrl",
        ("return" | "enter", false) => "Enter",
        ("return" | "enter", true) => "Entrée",
        ("escape" | "esc", false) => "Esc",
        ("escape" | "esc", true) => "Échap",
        ("command" | "win" | "super" | "meta" | "cmd", _) => "Windows",
        ("option" | "alt", _) => "Alt",
        ("shift" | "rightshift", false) => "Shift",
        ("shift" | "rightshift", true) => "Maj",
        ("backspace", true) => "Retour arrière",
        ("delete" | "forwarddelete", true) => "Suppr",
        ("space", true) => "Espace",
        _ => {
            let mut letters = key.chars();
            return letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect())
                .unwrap_or_default();
        }
    };
    named.to_string()
}

impl Step {
    pub fn new(
        command: &Command,
        element: Option<&Map<String, Value>>,
        text: String,
        window: String,
        table: Option<&ElementTable>,
    ) -> Self {
        let line_of = |element: &Map<String, Value>| {
            let name = normalize(&element_name(&Value::Object(element.clone())));
            lines(table).into_iter().find(|line| line.contains(&name))
        };
        let typed = matches!(command.verb.as_str(), "type" | "el_type").then(|| {
            normalize(
                command
                    .args
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            )
        });
        Self {
            line: crate::undo::name(command),
            text,
            place: place(command, element),
            expected: element.and_then(ElementExpectation::from_element),
            typed,
            window,
            items: lines(table),
            own: element.and_then(line_of),
            since: Instant::now(),
            drawn: Instant::now(),
        }
    }

    /// Where the thing is now, when the person scrolled or moved the window.
    pub fn moved_to(&self, table: Option<&ElementTable>) -> Option<Place> {
        let expected = self.expected.as_ref()?;
        let UiaMatch::Unique(n) = find_expected(table, &expected.title, expected) else {
            return None;
        };
        let (_, element) = table?.elements.iter().find(|(at, _)| *at == n)?;
        let side = |key: &str| element.get(key).and_then(Value::as_i64);
        let place = [side("x")?, side("y")?, side("w")?, side("h")?];
        (Some(place) != self.place).then_some(place)
    }

    /// Whether the screen shows that the person did it.
    pub fn is_done(&self, window: &str, table: Option<&ElementTable>) -> bool {
        if table.is_none() {
            return false;
        }
        if window != self.window {
            return true;
        }
        let now = lines(table);
        if let Some(typed) = &self.typed {
            let has = |line: &String| !typed.is_empty() && line.contains(typed.as_str());
            return now
                .iter()
                .any(|line| has(line) && !self.items.contains(line));
        }
        self.own.as_ref().is_some_and(|own| !now.contains(own))
            || now.symmetric_difference(&self.items).count() >= NEWS
    }
}

fn lines(table: Option<&ElementTable>) -> HashSet<String> {
    table
        .map(|table| crate::small::items(table, usize::MAX))
        .unwrap_or_default()
        .iter()
        .map(|line| normalize(line))
        .collect()
}

/// The ring and the words beside it, as Echo's client draws them.
pub(crate) fn drawing(
    place: Option<Place>,
    text: &str,
    frame: (i64, i64),
    ttl_ms: u64,
    keep: bool,
) -> Vec<Value> {
    let (width, height) = frame;
    let mut shapes = Vec::new();
    let mut note = json!({"text": text, "id": "guide", "keep": keep});
    match place {
        Some([x, y, w, h]) => {
            let (middle, center) = (x + w / 2, y + h / 2);
            // A ring round a wide field would cover half the window.
            let (top, bottom, shape) = if w > 3 * h.max(1) {
                let (left, top) = ((x - 6).max(0), (y - 6).max(0));
                let right = (x + w + 6).min(width - 1);
                let bottom = (y + h + 6).min(height - 1);
                let shape = json!({"shape": "rect", "params":
                    {"x": left, "y": top, "w": (right - left).max(1), "h": (bottom - top).max(1)}});
                (top, bottom, shape)
            } else {
                let r = ((w * w + h * h) as f64).sqrt() as i64 / 2 + 5;
                let shape = json!({"shape": "circle", "params":
                    {"x": middle - r, "y": center - r, "w": 2 * r, "h": 2 * r}});
                (center - r, center + r, shape)
            };
            shapes.push(shape);
            // The words go below, or above when there is no room.
            let gap = height / 9;
            let below = bottom + gap + height / 20 < height;
            let (at, tip) = match below {
                true => (bottom + gap, bottom),
                false => (top - gap, top),
            };
            note["x"] = json!(middle.clamp(0, width - 1));
            note["y"] = json!(at.clamp(0, height - 1));
            note["arrow_x"] = json!(middle.clamp(0, width - 1));
            note["arrow_y"] = json!(tip.clamp(0, height - 1));
        }
        None => {
            note["x"] = json!(width / 2);
            note["y"] = json!(height / 6);
        }
    }
    shapes.push(json!({"shape": "note", "params": note}));
    for shape in &mut shapes {
        shape["ttl_ms"] = json!(ttl_ms);
    }
    shapes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_to_be_shown_is_heard_in_both_languages() {
        for (said, kind, what, french) in [
            (
                "Walk me through changing my wallpaper.",
                Kind::Walk,
                "changing my wallpaper",
                false,
            ),
            (
                "walk me through how to add a printer",
                Kind::Walk,
                "add a printer",
                false,
            ),
            (
                "Can you guide me through adding a printer?",
                Kind::Walk,
                "adding a printer",
                false,
            ),
            (
                "Show me how to crop a photo step by step",
                Kind::Walk,
                "crop a photo",
                false,
            ),
            (
                "Guide-moi pour changer le fond d'écran",
                Kind::Walk,
                "changer le fond d'écran",
                true,
            ),
            (
                "montre-moi comment recadrer une photo étape par étape",
                Kind::Walk,
                "recadrer une photo",
                true,
            ),
            ("Circle the Save button", Kind::Point, "save", false),
            ("Where is the export button?", Kind::Point, "export", false),
            (
                "show me where the settings icon is",
                Kind::Point,
                "settings",
                false,
            ),
            (
                "Entoure le bouton Enregistrer",
                Kind::Point,
                "enregistrer",
                true,
            ),
            ("où est le bouton exporter ?", Kind::Point, "exporter", true),
            (
                "What does the Export button do?",
                Kind::Explain,
                "export",
                false,
            ),
            ("what is the sync icon for", Kind::Explain, "sync", false),
            (
                "À quoi sert le bouton Exporter ?",
                Kind::Explain,
                "exporter",
                true,
            ),
        ] {
            let request = request(said).unwrap_or_else(|| panic!("{said}"));
            assert_eq!(
                (
                    request.kind,
                    request.what.to_lowercase().as_str(),
                    request.french
                ),
                (kind, what, french),
                "{said}"
            );
            assert!(is_clear(said), "{said}");
        }
    }

    #[test]
    fn questions_about_the_world_stay_with_jarvis() {
        for said in [
            "show me how to cook pasta",
            "where is Lyon",
            "what is a black hole",
            "what does photosynthesis do",
            "explain gravity",
            "où est Lyon",
            "circle back to that later",
            "what does this button do",
            "open the menu",
        ] {
            assert!(!is_clear(said), "{said}");
        }
        // After "Echo" it can only be the screen.
        assert_eq!(
            request("show me how to crop a photo").unwrap().kind,
            Kind::Walk
        );
        assert_eq!(request("where is export").unwrap().what, "export");
        assert_eq!(request("what does this button do"), None);
    }

    #[test]
    fn a_drawing_stays_inside_the_screen() {
        for place in [
            [0, 0, 30, 30],
            [1180, 780, 20, 20],
            [100, 790, 900, 10],
            [500, 300, 90, 30],
        ] {
            let shapes = drawing(Some(place), "Click", (1200, 800), 1000, true);
            assert_eq!(shapes.len(), 2);
            let note = &shapes[1]["params"];
            for (key, limit) in [("x", 1200), ("arrow_x", 1200), ("y", 800), ("arrow_y", 800)] {
                assert!(
                    (0..limit).contains(&note[key].as_i64().unwrap()),
                    "{place:?} {note}"
                );
            }
        }
    }
}
