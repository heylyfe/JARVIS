//! "Undo that": the commands of a request, taken back from last to first.
//!
//! TerpPilot (https://github.com/OnlyTerp/TerpPilot, Apache-2.0) has the same
//! idea; this is our own code. Only what an app can really take back is on the
//! list. The rest stops it, and is said.

use crate::phrases::spoken;
use freefall_lines::commands::quote;
use freefall_lines::elements::element_role;
use freefall_lines::Command;
use serde_json::Value;

/// Plain "undo" stays one Ctrl+Z.
pub(crate) fn is_request(task: &str) -> bool {
    matches!(
        spoken(task).as_str(),
        "undo that"
            | "undo it"
            | "undo this"
            | "undo all that"
            | "undo everything"
            | "undo the last thing"
            | "undo what you did"
            | "take that back"
            | "annule ça"
            | "défais ça"
            | "annule tout ça"
            | "annule ce que tu as fait"
    )
}

/// Plain "undo" is not a request to undo again.
pub(crate) fn is_undo(task: &str) -> bool {
    is_request(task) || matches!(spoken(task).as_str(), "undo" | "annuler")
}

/// The command in words, with the name of what it pressed.
pub(crate) fn name(command: &Command) -> String {
    match command.args.get("element") {
        Some(element) => {
            let number = format!("#{}", command.int("el"));
            let name = quote(&freefall_lines::commands::element_name(element));
            command.raw.replacen(&number, &name, 1)
        }
        None => command.raw.clone(),
    }
}

enum Back {
    /// Nothing to take back, such as Copy or a moved pointer.
    Nothing,
    Line(String),
    /// Cannot be taken back, and why.
    Stays(String),
}

/// What can be taken back for the last action that changed something.
pub(crate) enum LastAction {
    Undoable {
        lines: Vec<String>,
        message: String,
        /// Where that action is in `done`.
        position: usize,
    },
    Cannot {
        why: String,
    },
    Nothing,
}

/// The last action that changed something, not counting pointer moves and waits.
/// The undo of a typed text clears it, a tick box goes back, and a drag is taken
/// back with Ctrl+Z (in Explorer that puts a moved file back).
pub(crate) fn last_action(done: &[Command]) -> LastAction {
    for (position, command) in done.iter().enumerate().rev() {
        match back(command) {
            Back::Nothing => {}
            Back::Line(line) => {
                let message = match command.verb.as_str() {
                    "type" | "el_type" => "This clears the typed text.".to_string(),
                    "el_press" => "This changes the setting back.".to_string(),
                    "drag" => "This moves it back.".to_string(),
                    _ => "This takes the last action back.".to_string(),
                };
                return LastAction::Undoable {
                    lines: vec![line],
                    message,
                    position,
                };
            }
            Back::Stays(why) => return LastAction::Cannot { why },
        }
    }
    LastAction::Nothing
}

/// The lines that take `done` back, ending with `done "..."`. None when it
/// changed nothing.
pub(crate) fn lines(done: &[Command]) -> Option<String> {
    let mut lines = Vec::new();
    let mut stays = None;
    let mut sent = false;
    for command in done.iter().rev() {
        match back(command) {
            Back::Nothing => {}
            Back::Line(line) => {
                sent |= keys(command) == "return";
                lines.push(line);
            }
            Back::Stays(why) => {
                stays = Some(why);
                break;
            }
        }
    }
    let words = match (lines.is_empty(), stays) {
        (true, None) => return None,
        (true, Some(why)) => format!("I can't undo that: {why}."),
        (false, Some(why)) => format!("I undid the last part. The rest stays: {why}."),
        (false, None) if sent => "Undone. Anything that was sent stays sent.".into(),
        (false, None) => "Undone.".into(),
    };
    lines.push(format!("done {}", quote(&words)));
    Some(lines.join("\n"))
}

/// The keys of a `press` line in one fixed order, such as `control+shift+t`.
fn keys(command: &Command) -> String {
    let keys = command.args.get("keys").and_then(Value::as_array);
    let mut keys: Vec<&str> = keys
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if command.verb != "press" || keys.is_empty() {
        return String::new();
    }
    let last = keys.pop().unwrap_or_default();
    keys.sort_unstable();
    keys.push(last);
    keys.join("+")
}

fn back(command: &Command) -> Back {
    let press = |keys: &str| Back::Line(format!("press {keys}"));
    match command.verb.as_str() {
        "type" | "el_type" | "drag" => press("ctrl+z"),
        "el_press" => pressed(command),
        "scroll" => Back::Line(format!(
            "scroll {} {} {} {}",
            command.int("x"),
            command.int("y"),
            -command.int("dx"),
            -command.int("dy")
        )),
        "open" => {
            let name = command.args.get("text").and_then(Value::as_str);
            Back::Stays(format!("I opened {}", name.unwrap_or("something")))
        }
        "press" => match keys(command).as_str() {
            "return"
            | "space"
            | "tab"
            | "backspace"
            | "delete"
            | "forwarddelete"
            | "control+backspace"
            | "control+delete"
            | "control+forwarddelete"
            | "control+v"
            | "control+shift+v"
            | "control+x"
            | "control+b"
            | "control+i"
            | "control+u"
            | "control+y" => press("ctrl+z"),
            "control+z" => press("ctrl+y"),
            "control+t" => press("ctrl+w"),
            "control+w" => press("ctrl+shift+t"),
            "control+shift+t" => press("ctrl+w"),
            "control+tab" => press("ctrl+shift+tab"),
            "control+shift+tab" => press("ctrl+tab"),
            "option+left" => press("alt+right"),
            "option+right" => press("alt+left"),
            "option+tab" => press("alt+tab"),
            "control+=" => press("ctrl+-"),
            "control+-" => press("ctrl+="),
            "volumeup" => press("volumedown"),
            "volumedown" => press("volumeup"),
            "mute" => press("mute"),
            "playpause" => press("playpause"),
            "f11" => press("f11"),
            "cmd+d" => press("win+d"),
            "control+c" | "control+a" | "control+l" | "control+f" | "escape" | "left" | "right"
            | "up" | "down" | "home" | "end" | "pageup" | "pagedown" | "control+home"
            | "control+end" | "f5" => Back::Nothing,
            _ => Back::Stays(format!(
                "I pressed {}",
                command.raw.trim_start_matches("press ")
            )),
        },
        "move" | "wait" | "inspect" | "el_focus" | "point_at" | "el_point" => Back::Nothing,
        verb if freefall_lines::draw::is_draw_verb(verb) => Back::Nothing,
        _ => Back::Stays(format!("I did {}", command.raw)),
    }
}

/// Only a tick box goes back by pressing it again.
fn pressed(command: &Command) -> Back {
    let Some(element) = command.args.get("element") else {
        return Back::Stays("I pressed something".into());
    };
    let name = freefall_lines::commands::element_name(element);
    let role = element.as_object().map(element_role).unwrap_or_default();
    match role.as_str() {
        "checkbox" | "switch" => Back::Line(format!("click @{}", quote(&name))),
        "field" | "textfield" | "textarea" | "searchfield" => Back::Nothing,
        _ => Back::Stays(format!("I pressed {name:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_lines::{parse_line, Parsed};

    fn taken_back(done: &[&str]) -> Option<String> {
        let done: Vec<Command> = done
            .iter()
            .map(
                |line| match parse_line(line, Some(1280), Some(720), 0, None, true) {
                    Some(Parsed::Command(command)) => command,
                    other => panic!("{line}: {other:?}"),
                },
            )
            .collect();
        lines(&done)
    }

    #[test]
    fn every_line_it_writes_is_a_line_echo_knows() {
        for line in [
            "type \"a\"",
            "press return",
            "press ctrl+t",
            "press ctrl+w",
            "press ctrl+shift+t",
            "press ctrl+tab",
            "press alt+left",
            "press alt+tab",
            "press ctrl+=",
            "press ctrl+-",
            "press volumeup",
            "press mute",
            "press win+d",
            "press ctrl+z",
            "press del",
            "scroll 10 20 0 300",
            "drag 1 2 3 4",
        ] {
            let back = taken_back(&[line]).unwrap_or_else(|| panic!("{line}"));
            let first = back.lines().next().unwrap();
            assert!(!first.starts_with("done"), "{line}: {back}");
            let parsed = parse_line(first, Some(1280), Some(720), 0, None, true);
            assert!(
                matches!(parsed, Some(Parsed::Command(_))),
                "{line}: {first}"
            );
        }
    }

    #[test]
    fn it_goes_from_last_to_first_and_says_what_stays() {
        assert_eq!(
            taken_back(&["press ctrl+t", "type \"cats\"", "press ctrl+a"]).unwrap(),
            "press ctrl+z\npress ctrl+w\ndone \"Undone.\""
        );
        let sent = taken_back(&["type \"hi\"", "press return"]).unwrap();
        assert!(sent.contains("stays sent"), "{sent}");
        // What came before the window opened is in another window.
        let opened = taken_back(&["type \"hi\"", "open \"Notepad\"", "type \"x\""]).unwrap();
        assert_eq!(opened.matches("ctrl+z").count(), 1, "{opened}");
        assert!(opened.contains("I opened Notepad"), "{opened}");
        assert!(taken_back(&["click 5 5"]).unwrap().contains("can't undo"));
        assert!(taken_back(&["press ctrl+s"])
            .unwrap()
            .contains("can't undo"));
        assert_eq!(taken_back(&["press ctrl+c"]), None);
    }

    #[test]
    fn plain_undo_stays_one_step() {
        assert!(is_request("Undo that, please."));
        assert!(is_request("Annule ça"));
        assert!(!is_request("undo"));
    }

    #[test]
    fn last_action_names_what_it_can_take_back_and_when_it_cannot() {
        let parse = |line: &str| match parse_line(line, Some(1280), Some(720), 0, None, true) {
            Some(Parsed::Command(command)) => command,
            other => panic!("{line}: {other:?}"),
        };
        let done = vec![parse("click 5 5"), parse("type \"hello\"")];
        match last_action(&done) {
            LastAction::Undoable { lines, message, position } => {
                assert_eq!(lines, vec!["press ctrl+z"]);
                assert!(message.contains("typed text"), "{message}");
                assert_eq!(position, 1);
            }
            _ => panic!("type should be undoable"),
        }
        // A pointer move after the typing changes nothing, so typing stays last.
        let done = vec![parse("type \"hi\""), parse("move 10 10")];
        assert!(matches!(last_action(&done), LastAction::Undoable { position: 0, .. }));
        let done = vec![parse("press ctrl+t"), parse("click 5 5")];
        match last_action(&done) {
            LastAction::Cannot { why } => assert!(why.contains("click"), "{why}"),
            _ => panic!("a plain click cannot be undone"),
        }
        assert!(matches!(last_action(&[parse("move 10 10")]), LastAction::Nothing));
    }
}
