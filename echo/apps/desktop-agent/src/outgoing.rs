//! What a line is about to send, and to whom, read from the screen and from
//! what this task typed. The person sees all of it before it goes out.

use crate::risk::{field_name, is_field, words, Typed};
use crate::uia::normalize;
use freefall_lines::commands::element_name;
use freefall_lines::elements::{element_role, ElementTable};
use serde_json::{Map, Value};

type Element = Map<String, Value>;

/// Echo's client reads 200 letters of a field, less the spaces at the end.
const CLIPPED: usize = 195;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Outgoing {
    /// "To", "Cc", "Subject" and "In", with what stands there.
    pub rows: Vec<(&'static str, String)>,
    pub text: String,
    /// What the person has to check themselves.
    pub notes: Vec<&'static str>,
}

const NO_ONE: &str = "I can't read who gets it. Check the window.";
const NOT_ALL: &str = "There may be more after this. Check the window.";
const AS_TYPED: &str = "This is what I typed. I can't read it back from the window.";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    To,
    Cc,
    Bcc,
    Subject,
    Search,
    Text,
}

fn kind(name: &str) -> Kind {
    let name = words(name);
    let is = |names: &[&str]| names.contains(&name.trim());
    let starts = |names: &[&str]| names.iter().any(|start| name.starts_with(start));
    if is(&[
        "to",
        "à",
        "recipients",
        "recipient",
        "destinataires",
        "destinataire",
    ]) || starts(&[" to recipients ", " à destinataires ", " to field "])
    {
        Kind::To
    } else if is(&["cc"]) || starts(&[" cc recipients ", " cc destinataires "]) {
        Kind::Cc
    } else if is(&["bcc", "cci"]) || starts(&[" bcc recipients ", " cci destinataires "]) {
        Kind::Bcc
    } else if is(&[
        "subject",
        "objet",
        "sujet",
        "add a subject",
        "ajouter un objet",
    ]) {
        Kind::Subject
    } else if starts(&[
        " search ",
        " address and search bar ",
        " recherche ",
        " rechercher ",
        " find ",
    ]) {
        Kind::Search
    } else {
        Kind::Text
    }
}

/// The word of a button that sends. A button that only opens a reply has the
/// same word, but then there is no text yet.
pub(crate) fn sends(element: &Element) -> bool {
    let name = words(&element_name(&Value::Object(element.clone())));
    let first = name.split_whitespace().next().unwrap_or_default();
    !is_field(&element_role(element))
        && [
            "send",
            "envoyer",
            "envoie",
            "post",
            "poster",
            "publish",
            "publier",
            "tweet",
            "reply",
            "répondre",
        ]
        .contains(&first)
}

/// Whether Return in a field of this name can send what stands in it.
pub(crate) fn is_message_field(name: &str) -> bool {
    let name = words(name);
    kind(&name) == Kind::Text
        && [
            " message ",
            " reply ",
            " répondre ",
            " réponse ",
            " comment ",
            " commentaire ",
            " chat ",
            " conversation ",
            " tweet ",
            " post ",
            " what s happening ",
        ]
        .iter()
        .any(|word| name.contains(word))
}

/// Return there takes a name, goes on, or searches.
pub(crate) fn is_other_field(name: &str) -> bool {
    kind(name) != Kind::Text
}

/// Whether the person asked to write to somebody.
pub(crate) fn is_message_task(task: &str) -> bool {
    let task = words(task);
    [
        " message ",
        " send ",
        " text ",
        " tell ",
        " reply ",
        " dm ",
        " email ",
        " e mail ",
        " mail ",
        " write to ",
        " whatsapp ",
        " discord ",
        " telegram ",
        " slack ",
        " messenger ",
        " envoie ",
        " envoyer ",
        " réponds ",
        " répondre ",
        " écris à ",
        " dis à ",
        " mail à ",
        " post ",
        " publie ",
        " poste ",
        " tweet ",
    ]
    .iter()
    .any(|word| task.contains(word))
}

/// Who gets it, when the field itself says so: "Message @bob".
fn named_in(field: &str) -> Option<String> {
    let lower = field.to_lowercase();
    // Lowercase letters can be longer than capitals, and then nothing fits.
    let rest = |start: &str| {
        lower
            .strip_prefix(start)
            .and_then(|rest| field.get(field.len() - rest.len()..))
    };
    if let Some(rest) = rest("message ").filter(|rest| rest.starts_with(['@', '#'])) {
        return Some(rest.trim().to_string());
    }
    [
        "message to ",
        "type a message to ",
        "type to ",
        "write to ",
        "write a message to ",
        "send a message to ",
        "send message to ",
        "reply to ",
        "chat with ",
        "envoyer un message à ",
        "envoyer un message dans ",
        "écrire à ",
        "écrire un message à ",
        "écrivez un message à ",
        "répondre à ",
    ]
    .iter()
    .find_map(|start| rest(start))
    .map(|name| name.trim().trim_end_matches('…').to_string())
    .filter(|name| !name.is_empty())
}

fn text<'a>(element: &'a Element, key: &str) -> &'a str {
    element.get(key).and_then(Value::as_str).unwrap_or("")
}

fn area(element: &Element) -> i64 {
    let side = |key| element.get(key).and_then(Value::as_i64).unwrap_or(0);
    side("w") * side("h")
}

/// People that stand as separate items beside a "To" field.
fn beside(field: &Element, table: &ElementTable) -> Vec<String> {
    let int = |element: &Element, key: &str| element.get(key).and_then(Value::as_i64).unwrap_or(0);
    let (top, bottom) = (int(field, "y"), int(field, "y") + int(field, "h"));
    let mut names = Vec::new();
    for (_, element) in &table.elements {
        let middle = int(element, "y") + int(element, "h") / 2;
        let name = element_name(&Value::Object(element.clone()));
        if !is_field(&element_role(element))
            && (top..=bottom).contains(&middle)
            && name.contains('@')
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    names
}

/// Everything that is about to go out. `adds` is text the line itself still
/// types. None when there is no text to be found.
pub(crate) fn read(
    table: Option<&ElementTable>,
    front: Option<&str>,
    typed: &[Typed],
    current: Option<&str>,
    adds: &str,
) -> Option<Outgoing> {
    let fields: Vec<(String, &Element)> = table
        .into_iter()
        .flat_map(|table| &table.elements)
        .filter(|(_, element)| is_field(&element_role(element)))
        .map(|(_, element)| (field_name(element), element))
        .collect();
    let typed_in = |name: &str| {
        typed
            .iter()
            .rev()
            .find(|entry| normalize(&entry.field) == normalize(name) && !entry.edited)
            .map(|entry| entry.text.trim())
            .filter(|text| !text.is_empty())
    };
    let mut found = Outgoing::default();
    for (label, wanted) in [
        ("To", Kind::To),
        ("Cc", Kind::Cc),
        ("Bcc", Kind::Bcc),
        ("Subject", Kind::Subject),
    ] {
        for (name, element) in fields.iter().filter(|(name, _)| kind(name) == wanted) {
            let mut people = Vec::new();
            if !matches!(wanted, Kind::Subject) {
                people = table
                    .map(|table| beside(element, table))
                    .unwrap_or_default();
            }
            let value = text(element, "value").trim();
            if !value.is_empty() && !people.iter().any(|name| name == value) {
                people.push(value.to_string());
            }
            if people.is_empty() {
                people.extend(typed_in(name).map(str::to_string));
            }
            if !people.is_empty() {
                found.rows.push((label, people.join(", ")));
            }
        }
    }
    let mut writing: Vec<_> = fields
        .iter()
        .filter(|(name, _)| kind(name) == Kind::Text)
        .collect();
    writing.sort_by_key(|(name, element)| {
        let here = current.is_some_and(|current| normalize(current) == normalize(name));
        (
            !here,
            text(element, "value").trim().is_empty(),
            !is_message_field(name),
            -area(element),
        )
    });
    let field = writing.first();
    let value = field.map_or("", |(_, element)| text(element, "value"));
    let own = field.and_then(|(name, _)| typed_in(name));
    // The browser shows an empty field with its hint in it.
    let hint = field.is_some_and(|(name, _)| normalize(name) == normalize(value));
    found.text = match own {
        Some(own)
            // The screen has no line breaks and may be cut.
            if normalize(own) == normalize(value)
                || (value.chars().count() >= CLIPPED
                    && normalize(own).starts_with(&normalize(value))) =>
        {
            own.to_string()
        }
        _ if !value.trim().is_empty() && !hint => {
            if value.chars().count() >= CLIPPED {
                found.notes.push(NOT_ALL);
            }
            value.trim().to_string()
        }
        _ => {
            // What went into a field we know the name of is not the message.
            let all: Vec<&str> = typed
                .iter()
                .filter(|entry| !entry.edited && kind(&entry.field) == Kind::Text)
                .map(|entry| entry.text.trim())
                .filter(|text| !text.is_empty())
                .collect();
            if !all.is_empty() {
                found.notes.push(AS_TYPED);
            }
            all.join("\n")
        }
    };
    found.text.push_str(adds.trim_end_matches(['\n', '\r']));
    if found.text.trim().is_empty() {
        return None;
    }
    let front = front.map(str::trim).filter(|title| !title.is_empty());
    if !found
        .rows
        .iter()
        .any(|(label, _)| ["To", "Cc", "Bcc"].contains(label))
    {
        let named = field
            .and_then(|(name, _)| named_in(name))
            .or_else(|| current.and_then(named_in));
        match named {
            Some(name) => found.rows.insert(0, ("To", name)),
            None => found.notes.insert(0, NO_ONE),
        }
    }
    found
        .rows
        .extend(front.map(|title| ("In", title.to_string())));
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table(elements: Value) -> ElementTable {
        let table =
            json!({"table": "t", "frame_seq": 1, "frame": [1000, 800], "elements": elements});
        freefall_lines::elements::parse_table(table.as_object().unwrap()).unwrap()
    }

    fn typed(field: &str, text: &str) -> Typed {
        Typed {
            field: field.into(),
            text: text.into(),
            edited: false,
        }
    }

    #[test]
    fn a_chat_names_the_person_and_the_whole_text() {
        let screen = table(json!([
            {"n": 1, "role": "textfield", "title": "Search", "value": "bob", "x": 0, "y": 0, "w": 900, "h": 90},
            {"n": 2, "role": "textfield", "title": "Message @bob", "value": "See you at 5", "x": 0, "y": 700, "w": 500, "h": 40},
        ]));
        let found = read(Some(&screen), Some("@bob - Discord"), &[], None, "").unwrap();
        assert_eq!(
            found.rows,
            [
                ("To", "@bob".to_string()),
                ("In", "@bob - Discord".to_string())
            ]
        );
        assert_eq!(found.text, "See you at 5");
        assert!(found.notes.is_empty());
        // A line that types the end of it and Return at once.
        let more = read(Some(&screen), None, &[], Some("Message @bob"), " sharp\n").unwrap();
        assert_eq!(more.text, "See you at 5 sharp");
    }

    #[test]
    fn a_mail_has_all_its_people_and_its_subject() {
        let screen = table(json!([
            {"n": 1, "role": "combobox", "title": "To recipients", "x": 100, "y": 100, "w": 400, "h": 30},
            {"n": 2, "role": "listitem", "title": "Ana (ana@example.com)", "x": 10, "y": 105, "w": 80, "h": 20},
            {"n": 3, "role": "textfield", "title": "Cc", "value": "leo@example.com", "x": 100, "y": 140, "w": 400, "h": 30},
            {"n": 4, "role": "textfield", "title": "Subject", "value": "Friday", "x": 100, "y": 180, "w": 400, "h": 30},
            {"n": 5, "role": "textfield", "title": "Message Body", "value": "Hi Ana", "x": 100, "y": 220, "w": 400, "h": 300},
        ]));
        let found = read(Some(&screen), None, &[], None, "").unwrap();
        assert_eq!(
            found.rows,
            [
                ("To", "Ana (ana@example.com)".to_string()),
                ("Cc", "leo@example.com".to_string()),
                ("Subject", "Friday".to_string()),
            ]
        );
        assert_eq!(found.text, "Hi Ana");
    }

    #[test]
    fn what_cannot_be_read_is_said() {
        let long = "word ".repeat(80);
        let clipped: String = long.chars().take(200).collect();
        let screen = table(json!([
            {"n": 1, "role": "textfield", "title": "Type a message", "value": clipped, "x": 0, "y": 700, "w": 500, "h": 40},
        ]));
        let found = read(Some(&screen), None, &[], None, "").unwrap();
        assert_eq!(found.notes, [NO_ONE, NOT_ALL]);
        // What this task typed is known in full.
        let own = [typed("Type a message", &long)];
        let found = read(Some(&screen), None, &own, None, "").unwrap();
        assert_eq!(found.notes, [NO_ONE]);
        assert_eq!(found.text, long.trim());
        // No field can be read at all.
        let blind = read(None, None, &[typed("", "hello")], None, "").unwrap();
        assert_eq!(
            (blind.text.as_str(), blind.notes),
            ("hello", vec![NO_ONE, AS_TYPED])
        );
        assert_eq!(read(None, None, &[], None, ""), None);
    }

    #[test]
    fn people_are_read_from_the_field_in_both_languages() {
        for (field, name) in [
            ("Message #general", Some("#general")),
            ("Type a message to Bob", Some("Bob")),
            ("Envoyer un message à @léa", Some("@léa")),
            ("Message Body", None),
            ("Type a message", None),
        ] {
            assert_eq!(named_in(field).as_deref(), name, "{field}");
        }
        assert!(is_message_field("Message @bob") && !is_message_field("To recipients"));
        assert!(is_message_task("Tell Bob on Discord I'm late") && !is_message_task("open notes"));
    }

    #[test]
    fn return_sends_in_a_chat_and_searches_elsewhere() {
        let screen = table(json!([
            {"n": 1, "role": "textfield", "title": "Search", "x": 0, "y": 0, "w": 900, "h": 90},
            {"n": 2, "role": "textfield", "title": "Message @bob", "x": 0, "y": 700, "w": 500, "h": 40},
        ]));
        let run = |task: &str, lines: &[&str]| {
            let mut gate = crate::risk::LineGate::for_task(task, None);
            let elements = crate::Elements {
                table: "t".into(),
                items: screen
                    .elements
                    .iter()
                    .map(|(n, element)| (*n, Value::Object(element.clone())))
                    .collect(),
            };
            let mut parser = freefall_lines::LineParser::new(
                Some(1000),
                Some(800),
                "pixels",
                Some(elements),
                true,
            )
            .unwrap();
            let mut last = None;
            for line in lines {
                let parsed = parser.feed(&format!("{line}\n"));
                let Some(freefall_lines::Parsed::Command(command)) = parsed.first() else {
                    panic!("{line}: {parsed:?}");
                };
                last = gate.outgoing(command, Some(&screen), None);
                gate.note_ran(command, Some(&screen));
            }
            last.map(|found| found.text)
        };
        let bob = "tell bob on discord hello";
        let hello = Some("hello".to_string());
        assert_eq!(run(bob, &["type #2 \"hello\"", "press return"]), hello);
        assert_eq!(run(bob, &["type #2 \"hello\\n\""]), hello);
        assert_eq!(run(bob, &["type \"hello\"", "press ctrl+return"]), hello);
        assert_eq!(run(bob, &["type #2 \"hello\"", "press shift+return"]), None);
        assert_eq!(run(bob, &["type #1 \"bob\"", "press return"]), None);
        assert_eq!(run("find cats", &["type \"cats\"", "press return"]), None);
        // The next message does not hold the one that went out.
        let two = [
            "type #2 \"hi\"",
            "press return",
            "type #2 \"hello\"",
            "press return",
        ];
        assert_eq!(run(bob, &two), hello);
    }
}
