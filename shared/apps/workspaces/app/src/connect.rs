//! Adds our hook to an agent's own settings file, and takes it out again.
//! Everything else in the file stays.

use crate::atomic_write;
use crate::chats::Agent;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub const HOOK_EXE: &str = "workspaces-hook.exe";
const MAX_FILE: u64 = 4 * 1024 * 1024;

/// The events we ask for, and which of them.
fn events(agent: Agent) -> &'static [(&'static str, &'static str)] {
    match agent {
        Agent::Claude => &[
            ("UserPromptSubmit", ""),
            ("PreToolUse", "AskUserQuestion"),
            ("PermissionRequest", ""),
            ("PostToolUse", ""),
            ("PostToolUseFailure", ""),
            (
                "Notification",
                "permission_prompt|elicitation_dialog|elicitation_url_dialog|elicitation_complete|elicitation_response",
            ),
            ("Stop", ""),
            ("StopFailure", ""),
            ("Interrupt", ""),
            ("SessionEnd", ""),
        ],
        Agent::Codex => &[
            ("UserPromptSubmit", ""),
            ("PermissionRequest", ""),
            ("PostToolUse", ""),
            ("Stop", ""),
            ("Interrupt", ""),
            ("SessionEnd", ""),
        ],
    }
}

/// The one thing that runs at each event.
pub fn handler(agent: Agent, hook: &Path) -> Value {
    let hook = hook.to_string_lossy();
    match agent {
        // Started directly, without a shell.
        Agent::Claude => json!({
            "type": "command", "command": hook, "args": [agent.id()], "timeout": 5
        }),
        // Codex gives it to a shell. This reads the same in cmd and PowerShell.
        Agent::Codex => json!({
            "type": "command",
            "command": format!("cmd.exe /d /c \"{hook}\" {}", agent.id()),
            "timeout": 3
        }),
    }
}

/// The line that is shown before you turn an agent on.
pub fn shown_line(agent: Agent, hook: &Path) -> String {
    let events: Vec<&str> = events(agent).iter().map(|(name, _)| *name).collect();
    let line = handler(agent, hook);
    format!("{line}\r\n\r\nIt runs at: {}.", events.join(", "))
}

pub fn settings_file(agent: Agent) -> Result<PathBuf, String> {
    let (own, folder, file) = match agent {
        Agent::Claude => ("CLAUDE_CONFIG_DIR", ".claude", "settings.json"),
        Agent::Codex => ("CODEX_HOME", ".codex", "hooks.json"),
    };
    let folder = match std::env::var_os(own).filter(|value| !value.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => {
            let home = std::env::var_os("USERPROFILE").ok_or("USERPROFILE is not set")?;
            PathBuf::from(home).join(folder)
        }
    };
    Ok(folder.join(file))
}

fn ours(handler: &Value) -> bool {
    handler["command"]
        .as_str()
        .is_some_and(|command| command.contains(HOOK_EXE))
}

fn parse(text: &str) -> Result<Map<String, Value>, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str(text) {
        Ok(Value::Object(root)) => Ok(root),
        Ok(_) => Err("its settings file has an unexpected shape".into()),
        Err(error) => Err(format!("its settings file could not be read: {error}")),
    }
}

/// The settings with our hook, or without it.
pub fn change(text: &str, agent: Agent, hook: Option<&Path>) -> Result<String, String> {
    let mut root = parse(text)?;
    let had_hooks = root.contains_key("hooks");
    let mut hooks = match root.get("hooks").cloned() {
        None => Map::new(),
        Some(Value::Object(hooks)) => hooks,
        Some(_) => return Err("the hooks in its settings file have an unexpected shape".into()),
    };
    let mut emptied = Vec::new();
    for (event, groups) in &mut hooks {
        let Value::Array(groups) = groups else {
            continue;
        };
        let before = groups.len();
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let had = list.len();
            list.retain(|handler| !ours(handler));
            had == list.len() || !list.is_empty()
        });
        if groups.is_empty() && before > 0 {
            emptied.push(event.clone());
        }
    }
    let removed = !emptied.is_empty();
    // In place, so that the order of the others stays.
    hooks.retain(|event, _| !emptied.contains(event));
    if let Some(hook) = hook {
        for (event, matcher) in events(agent) {
            let mut group = Map::new();
            if !matcher.is_empty() {
                group.insert("matcher".into(), json!(matcher));
            }
            group.insert("hooks".into(), json!([handler(agent, hook)]));
            match hooks.entry(*event).or_insert_with(|| json!([])) {
                Value::Array(groups) => groups.push(Value::Object(group)),
                _ => return Err(format!("its {event} hooks have an unexpected shape")),
            }
        }
    }
    if !hooks.is_empty() || (had_hooks && !removed) {
        root.insert("hooks".into(), Value::Object(hooks));
    } else if had_hooks {
        root.shift_remove("hooks");
    }
    let mut text = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
    text.push('\n');
    Ok(text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Off,
    On,
    /// It is there, but the agent runs no hooks at all.
    Blocked,
}

pub fn link(text: &str) -> Link {
    let Ok(root) = parse(text) else {
        return Link::Off;
    };
    let groups = root.get("hooks").and_then(Value::as_object);
    let on = groups.is_some_and(|hooks| {
        let groups = hooks.values().filter_map(Value::as_array).flatten();
        let lists = groups.filter_map(|group| group["hooks"].as_array());
        lists.flatten().any(ours)
    });
    match (on, root.get("disableAllHooks")) {
        (false, _) => Link::Off,
        (true, Some(Value::Bool(true))) => Link::Blocked,
        (true, _) => Link::On,
    }
}

fn read(path: &Path) -> Result<String, String> {
    match fs::metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error.to_string()),
        Ok(about) if about.len() > MAX_FILE => return Err("its settings file is too large".into()),
        Ok(_) => {}
    }
    fs::read_to_string(path).map_err(|error| error.to_string())
}

pub fn linked(path: &Path) -> Link {
    read(path).map_or(Link::Off, |text| link(&text))
}

/// Turns the hook on or off in this settings file.
pub fn set(path: &Path, agent: Agent, hook: Option<&Path>) -> Result<(), String> {
    let text = read(path)?;
    if hook.is_none() && text.is_empty() {
        return Ok(());
    }
    let changed = change(&text, agent, hook)?;
    // A link to a file elsewhere stays a link.
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.into());
    atomic_write(&real, changed.as_bytes()).map_err(|error| error.to_string())
}
