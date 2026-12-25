//! The AI programs a person already has: Claude Code, Codex, and any other
//! that speaks the Agent Client Protocol (https://agentclientprotocol.com).
//!
//! Each is run unchanged, with the sign-in it already has. Nothing here signs
//! in, reads a sign-in, installs or downloads.

mod acp;
mod process;

pub use acp::Acp;
pub use process::{find_program, words_of, Folder, Program, Unblocked};

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Which program, and how it wants to be spoken to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cli {
    ClaudeCode,
    Codex,
    /// The command that makes a program speak the Agent Client Protocol.
    Acp(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// What the program uses unless it is told otherwise.
    pub default: bool,
}

/// A program that is offered without being added first, when it is installed.
pub struct Known {
    pub name: &'static str,
    pub command: &'static str,
}

const fn known(name: &'static str, command: &'static str) -> Known {
    Known { name, command }
}

/// Commands from the protocol's own registry, read 2026-12-23:
/// https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json
pub const KNOWN: &[Known] = &[
    known("Mistral Vibe", "vibe-acp"),
    known("OpenCode", "opencode acp"),
    known("Gemini CLI", "gemini --acp"),
    known("GitHub Copilot", "copilot --acp"),
    known("Cursor", "cursor-agent acp"),
    known("Grok Build", "grok agent stdio"),
    known("Qwen Code", "qwen --acp"),
    known("Kimi Code", "kimi acp"),
    known("Kiro", "kiro-cli acp"),
    known("Goose", "goose acp"),
    known("Kilo", "kilo acp"),
    known("Muse Code", "muse acp"),
];

/// Splits a command into its words. Quotes keep words with spaces together.
pub fn command_words(command: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut quoted = false;
    let mut any = false;
    for letter in command.chars() {
        match letter {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            _ if letter.is_whitespace() && !quoted => {
                if any {
                    words.push(String::new());
                }
                any = false;
            }
            _ => {
                words.last_mut().expect("never empty").push(letter);
                any = true;
            }
        }
    }
    if !any {
        words.pop();
    }
    words
}

/// The file a command starts, if it is on this PC.
pub fn program_of(command: &str) -> Option<PathBuf> {
    let name = command_words(command).into_iter().next()?;
    let path = Path::new(&name);
    if path.is_absolute() {
        return path.is_file().then(|| path.to_owned());
    }
    // A path from the current folder could be anything.
    if name.contains(['/', '\\', ':']) {
        return None;
    }
    find_program(&name)
}

impl Cli {
    pub fn installed(&self) -> bool {
        match self {
            Self::ClaudeCode => find_program("claude").is_some(),
            Self::Codex => find_program("codex").is_some(),
            Self::Acp(command) => program_of(command).is_some(),
        }
    }

    /// Asks the program itself which models it has. Another program may have
    /// none to choose from, which is an empty list. No question is sent to a
    /// model, so this costs nothing.
    pub fn models(&self, timeout: Duration) -> Result<Vec<Model>, String> {
        let models = match self {
            Self::ClaudeCode => claude_models(timeout)?,
            Self::Codex => codex_models(timeout)?,
            Self::Acp(command) => Acp::start(command, "", timeout, &|| Ok(()))?.models,
        };
        Ok(models)
    }
}

fn claude_models(timeout: Duration) -> Result<Vec<Model>, String> {
    let program = find_program("claude").ok_or("it is not installed")?;
    let mut command = Command::new(program);
    command
        .args(["-p", "--input-format", "stream-json"])
        .args(["--output-format", "stream-json", "--verbose"])
        .args(["--no-session-persistence", "--tools", ""])
        .args(["--strict-mcp-config", "--setting-sources", ""])
        .args(["--disable-slash-commands", "--no-chrome"]);
    let mut program = Program::start(command, Folder::new()?)?;
    let question = json!({
        "type": "control_request",
        "request_id": "models",
        "request": {"subtype": "initialize"},
    });
    program.ask(format!("{question}\n"));
    let mut models = Vec::new();
    program.answer(timeout, &|| Ok(()), &mut |event| {
        if event["type"] != "control_response" {
            return Ok(false);
        }
        models = claude_list(&event["response"]["response"]["models"]);
        Ok(true)
    })?;
    some(models)
}

/// Claude Code calls them "Opus" and tells the version in the description.
fn claude_list(list: &Value) -> Vec<Model> {
    let list = list.as_array().map_or(&[][..], Vec::as_slice);
    let text = |model: &Value, key: &str| model[key].as_str().unwrap_or_default().to_owned();
    let is_default = |model: &&Value| model["value"] == "default";
    let default = list.iter().find(is_default);
    let default = default.map(|model| text(model, "resolvedModel"));
    list.iter()
        .filter(|model| !is_default(model))
        .map(|model| {
            let short = text(model, "displayName");
            let about = text(model, "description");
            let first = about.split(" · ").next().unwrap_or_default();
            let name = if first.starts_with(&short) && first.len() < 40 {
                first
            } else {
                &short
            };
            Model {
                id: text(model, "value"),
                name: format!("Claude {name}"),
                default: default == Some(text(model, "resolvedModel")),
            }
        })
        .filter(|model| !model.id.is_empty())
        .collect()
}

fn codex_models(timeout: Duration) -> Result<Vec<Model>, String> {
    let program = find_program("codex").ok_or("it is not installed")?;
    let mut command = Command::new(program);
    command.arg("app-server");
    let mut program = Program::start(command, Folder::new()?)?;
    for message in [
        json!({"method": "initialize", "id": 0, "params": {"clientInfo": client()}}),
        json!({"method": "initialized", "params": {}}),
        json!({"method": "model/list", "id": 1, "params": {"limit": 100}}),
    ] {
        program.ask(format!("{message}\n"));
    }
    let mut models = Vec::new();
    program.answer(timeout, &|| Ok(()), &mut |event| {
        if event["id"] != 1 {
            return Ok(false);
        }
        if !event["error"].is_null() {
            return Err(words_of(&event["error"]["message"]));
        }
        models = codex_list(&event["result"]["data"]);
        Ok(true)
    })?;
    some(models)
}

fn codex_list(list: &Value) -> Vec<Model> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["hidden"] != true)
        .map(|model| Model {
            id: text(&model["model"]),
            name: text(&model["displayName"]),
            default: model["isDefault"] == true,
        })
        .filter(|model| !model.id.is_empty() && !model.name.is_empty())
        .collect()
}

pub(crate) fn client() -> Value {
    json!({"name": "lyfeos-echo", "title": "Echo", "version": env!("CARGO_PKG_VERSION")})
}

fn some(models: Vec<Model>) -> Result<Vec<Model>, String> {
    if models.is_empty() {
        return Err("it did not say which models it has".into());
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_split_at_spaces_outside_quotes() {
        let words = command_words(r#" "C:\My tools\x.exe"  --acp "" a"b c" "#);
        assert_eq!(words, [r"C:\My tools\x.exe", "--acp", "", "ab c"]);
        assert!(command_words("  ").is_empty());
        assert_eq!(program_of("./tool"), None);
        assert_eq!(program_of(r"tools\x.exe"), None);
        assert_eq!(program_of(""), None);
    }

    /// Shortened from what Claude Code 2.1.357 and Codex 0.180.0 answered.
    #[test]
    fn the_programs_own_lists_are_read() {
        let claude = claude_list(&json!([
            {"value": "default", "resolvedModel": "claude-opus-5-6",
             "displayName": "Default (recommended)", "description": "Use the default model"},
            {"value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus",
             "description": "Opus 5.6 · For complex work · $4/$20 per Mtok"},
            {"value": "haiku", "resolvedModel": "claude-haiku-5-5", "displayName": "Haiku",
             "description": "Fastest for quick answers"},
        ]));
        let model = |id: &str, name: &str, default| Model {
            id: id.into(),
            name: name.into(),
            default,
        };
        assert_eq!(
            claude,
            [
                model("opus", "Claude Opus 5.6", true),
                model("haiku", "Claude Haiku", false),
            ]
        );
        let codex = codex_list(&json!([
            {"model": "gpt-6.3-astra", "displayName": "GPT-6.3-Astra", "isDefault": true},
            {"model": "old", "displayName": "Old", "hidden": true},
            {"model": "gpt-6-luna", "displayName": "GPT-6-Luna", "hidden": false},
        ]));
        assert_eq!(
            codex,
            [
                model("gpt-6.3-astra", "GPT-6.3-Astra", true),
                model("gpt-6-luna", "GPT-6-Luna", false),
            ]
        );
        assert!(claude_list(&Value::Null).is_empty());
    }
}
