//! Short card for a long Echo job: what it clicked and typed, and whether the
//! last action can be undone.

use crate::undo::{self, LastAction};
use freefall_lines::commands::{element_name, quote};
use freefall_lines::elements::element_role;
use freefall_lines::Command;
use serde_json::{json, Value};
use std::time::Duration;

/// A job must have been acting at least this long to get a card.
pub const LONG_JOB: Duration = Duration::from_secs(30);
const MAX_LINES: usize = 4;
const MAX_CHARS: usize = 88;

/// The card for a finished job, or None when it was short or did nothing.
pub fn card(elapsed: Duration, done: &[Command]) -> Option<Value> {
    if elapsed < LONG_JOB || done.is_empty() {
        return None;
    }
    let mut actions: Vec<String> = done.iter().filter_map(describe).collect();
    if actions.is_empty() {
        actions.push("Looked at the screen".to_string());
    }
    let actions = few_lines(actions);
    let (undo, undo_note) = match undo::last_action(done) {
        LastAction::Undoable { message, .. } => ("available", message),
        LastAction::Cannot { why } => ("cannot", format!("cannot undo this one: {why}.")),
        LastAction::Nothing => ("cannot", "cannot undo this one: nothing changed.".to_string()),
    };
    Some(json!({
        "actions": actions,
        "undo": undo,
        "undo_note": undo_note,
    }))
}

fn element_label(command: &Command) -> Option<String> {
    let element = command.args.get("element")?;
    Some(quote(&element_name(element)))
}

fn describe(command: &Command) -> Option<String> {
    let verb = command.verb.as_str();
    let line = match verb {
        "type" => {
            let text = command.args.get("text").and_then(Value::as_str).unwrap_or("");
            format!("Typed {}", quote(text))
        }
        "el_type" => {
            let text = command.args.get("text").and_then(Value::as_str).unwrap_or("");
            match element_label(command) {
                Some(name) => format!("Typed {} into {}", quote(text), name),
                None => format!("Typed {}", quote(text)),
            }
        }
        "click" | "el_click" | "double_click" | "right_click" | "el_press" => {
            match element_label(command) {
                Some(name) => {
                    let role = command
                        .args
                        .get("element")
                        .and_then(|element| element.as_object())
                        .map(element_role)
                        .unwrap_or_default();
                    if verb == "el_press" && matches!(role.as_str(), "checkbox" | "switch") {
                        format!("Changed setting {}", name)
                    } else {
                        format!("Clicked {}", name)
                    }
                }
                None => {
                    let text = command.args.get("text").and_then(Value::as_str);
                    match text {
                        Some(text) if !text.trim().is_empty() => format!("Clicked {}", quote(text)),
                        _ => "Clicked on the screen".to_string(),
                    }
                }
            }
        }
        "open" => {
            let name = command.args.get("text").and_then(Value::as_str).unwrap_or("something");
            format!("Opened {}", quote(name))
        }
        "press" => {
            let keys: Vec<&str> = command
                .args
                .get("keys")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if keys.is_empty() {
                format!("Pressed {}", command.raw.trim_start_matches("press "))
            } else {
                format!("Pressed {}", keys.join("+"))
            }
        }
        "drag" | "el_drag" => "Dragged on the screen".to_string(),
        "scroll" => "Scrolled".to_string(),
        "move" | "wait" | "inspect" | "el_focus" | "point_at" | "el_point" => return None,
        verb if freefall_lines::draw::is_draw_verb(verb) => return None,
        _ => command.raw.trim().to_string(),
    };
    Some(clip(&line))
}

fn clip(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= MAX_CHARS {
        return clean;
    }
    let mut short: String = clean.chars().take(MAX_CHARS.saturating_sub(1)).collect();
    short.push('…');
    short
}

fn few_lines(actions: Vec<String>) -> Vec<String> {
    if actions.len() <= MAX_LINES {
        return actions;
    }
    let earlier = actions.len() - (MAX_LINES - 1);
    let mut lines = vec![format!("+{earlier} earlier actions")];
    lines.extend(actions.into_iter().skip(earlier));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_lines::{parse_line, Parsed};

    fn commands(lines: &[&str]) -> Vec<Command> {
        lines
            .iter()
            .map(|line| match parse_line(line, Some(1280), Some(720), 0, None, true) {
                Some(Parsed::Command(command)) => command,
                other => panic!("{line}: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn short_jobs_have_no_card() {
        let done = commands(&["type \"hi\""]);
        assert!(card(Duration::from_secs(29), &done).is_none());
        assert!(card(LONG_JOB, &[]).is_none());
    }

    #[test]
    fn long_job_card_lists_clicks_and_typed_text_and_offers_undo() {
        let done = commands(&[
            "click 10 20",
            "type \"hello\"",
            "type \"world\"",
            "click 30 40",
            "type \"last\"",
        ]);
        let result = card(Duration::from_secs(31), &done).expect("long job card");
        let actions: Vec<&str> = result["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(actions.len(), 4, "{actions:?}");
        assert!(actions[0].contains("earlier actions"), "{actions:?}");
        assert_eq!(actions[3], "Typed \"last\"");
        assert_eq!(result["undo"], "available");
        assert!(result["undo_note"].as_str().unwrap().contains("typed text"), "{result}");
        // A typed text it can clear.
        assert_eq!(
            card(Duration::from_secs(30), &commands(&["type \"hi\""])).unwrap()["undo"],
            "available"
        );
    }

    #[test]
    fn card_says_cannot_undo_this_one_when_last_action_stays() {
        let done = commands(&["type \"hi\"", "open \"Notepad\""]);
        let result = card(Duration::from_secs(45), &done).unwrap();
        assert_eq!(result["undo"], "cannot");
        assert!(
            result["undo_note"].as_str().unwrap().starts_with("cannot undo this one"),
            "{result}"
        );
        let actions = result["actions"].as_array().unwrap();
        assert!(actions.iter().any(|line| line.as_str().unwrap().contains("Typed")));
        assert!(actions.iter().any(|line| line.as_str().unwrap().contains("Opened")));
        // A plain click stays too.
        let result = card(Duration::from_secs(40), &commands(&["click 10 20"])).unwrap();
        assert_eq!(result["undo"], "cannot");
        assert!(result["undo_note"].as_str().unwrap().contains("cannot undo this one"));
    }

    #[test]
    fn tick_box_can_change_the_setting_back_and_drag_moves_back() {
        let mut tick = commands(&["click 10 20"]).remove(0);
        tick.verb = "el_press".into();
        tick.args = serde_json::Map::new();
        tick.args.insert(
            "element".into(),
            serde_json::json!({"role": "checkbox", "name": "Dark mode"}),
        );
        let result = card(Duration::from_secs(35), &[tick]).unwrap();
        assert_eq!(result["undo"], "available");
        assert!(result["undo_note"].as_str().unwrap().contains("setting"), "{result}");
        assert!(result["actions"][0].as_str().unwrap().starts_with("Changed setting"), "{result}");

        let drag = commands(&["drag 1 2 3 4"]);
        let result = card(Duration::from_secs(35), &drag).unwrap();
        assert_eq!(result["undo"], "available");
        assert_eq!(result["undo_note"], "This moves it back.");
    }

    #[test]
    fn a_long_job_that_only_moved_the_pointer_says_it_cannot_undo() {
        let done = commands(&["move 10 20", "wait 100"]);
        let result = card(Duration::from_secs(60), &done).unwrap();
        assert_eq!(result["actions"][0], "Looked at the screen");
        assert_eq!(result["undo"], "cannot");
        assert!(result["undo_note"].as_str().unwrap().contains("nothing changed"));
    }
}
