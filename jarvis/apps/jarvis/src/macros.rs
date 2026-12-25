//! Plays a macro that the user recorded in Automation. JARVIS never sends mouse
//! or keyboard input itself: Automation plays it, with its own stop button.

use std::{path::PathBuf, process::Command, sync::Arc};

use automation_macros::{find, folder, load, Macro, Named};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    adapters::LaunchReceipt,
    cancellation::CancelToken,
    error::{CoreError, Result},
    tool::{
        ActionClass, ConfirmationRequirement, PermissionLevel, Tool, ToolContext, ToolDefinition,
        ToolResult, Verification,
    },
    tools::parse_args,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacroInfo {
    pub name: String,
    /// What it does, for the question before it plays.
    pub summary: String,
}

pub trait MacroPort: Send + Sync {
    /// The saved macro with this name, or an error that lists the names there are.
    fn find(&self, name: &str) -> Result<MacroInfo>;

    fn play(&self, name: &str, cancel: &CancelToken) -> Result<LaunchReceipt>;

    /// Starts to record what the person does. Without a name Automation asks
    /// for one at the end.
    fn record(&self, _name: &str, _cancel: &CancelToken) -> Result<LaunchReceipt> {
        not_connected()
    }
}

#[derive(Debug, Default)]
pub struct UnavailableMacros;

fn not_connected<T>() -> Result<T> {
    Err(CoreError::ToolUnavailable(
        "Automation is not connected, so there are no macros to play".to_string(),
    ))
}

impl MacroPort for UnavailableMacros {
    fn find(&self, _name: &str) -> Result<MacroInfo> {
        not_connected()
    }

    fn play(&self, _name: &str, _cancel: &CancelToken) -> Result<LaunchReceipt> {
        not_connected()
    }
}

/// The macros in the user's own folder, played by the installed Automation app.
#[derive(Clone, Debug)]
pub struct LocalMacros {
    folder: PathBuf,
    program: PathBuf,
}

impl LocalMacros {
    pub fn new(folder: PathBuf, program: PathBuf) -> Self {
        Self { folder, program }
    }

    /// `None` where there is no Windows user profile.
    pub fn for_user() -> Option<Self> {
        let roaming = PathBuf::from(std::env::var_os("APPDATA")?);
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        (roaming.is_absolute() && local.is_absolute()).then(|| {
            Self::new(
                folder(&roaming),
                local.join("Programs/LyfeOS/automation/launch.exe"),
            )
        })
    }
}

impl LocalMacros {
    fn start(&self, args: [&str; 2]) -> Result<()> {
        Command::new(&self.program)
            .args(args)
            .spawn()
            .map(drop)
            .map_err(|error| {
                CoreError::ToolFailed(format!(
                    "Automation did not start; is it installed? {error}"
                ))
            })
    }
}

impl MacroPort for LocalMacros {
    fn find(&self, name: &str) -> Result<MacroInfo> {
        let (saved, _) = load::<Macro>(&self.folder);
        if let Some(found) = find(&saved, name) {
            let what = &found.item;
            let times = match what.repeat {
                1 => String::new(),
                times => format!(", {times} times"),
            };
            return Ok(MacroInfo {
                name: what.name.clone(),
                summary: format!("{}{times}", what.summary()),
            });
        }
        let names: Vec<_> = saved.iter().take(10).map(|it| it.item.name()).collect();
        Err(CoreError::ToolFailed(if names.is_empty() {
            "There are no macros yet; record one in Automation first".to_string()
        } else {
            format!(
                "There is no macro called {name}; the saved ones are: {}",
                names.join(", ")
            )
        }))
    }

    fn play(&self, name: &str, cancel: &CancelToken) -> Result<LaunchReceipt> {
        let found = self.find(name)?;
        cancel.check()?;
        self.start(["--play", &found.name])?;
        Ok(LaunchReceipt {
            detail: format!("Automation was asked to play {}", found.name),
            synthetic: false,
        })
    }

    fn record(&self, name: &str, cancel: &CancelToken) -> Result<LaunchReceipt> {
        cancel.check()?;
        self.start(["--record", name])?;
        Ok(LaunchReceipt {
            detail: format!(
                "I'm watching. Press {} or click the little box when you are done",
                stop_keys()
            ),
            synthetic: false,
        })
    }
}

fn stop_keys() -> hotkeys::Keys {
    hotkeys::Saved::load().keys(hotkeys::Shortcut::RecordMacro)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlayMacroArgs {
    name: String,
}

/// The tool for "watch me do this".
pub(crate) struct RecordMacroTool {
    pub port: Arc<dyn MacroPort>,
}

fn name_to_learn(arguments: &Value) -> Result<String> {
    let name = parse_args::<PlayMacroArgs>(arguments)?.name;
    if name.trim().is_empty() {
        return Ok(String::new());
    }
    automation_macros::clean_name(&name).map_err(CoreError::InvalidArguments)
}

impl Tool for RecordMacroTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "record_macro".to_string(),
            description: "Record what the user does with the mouse and keyboard as a macro with this name, in Automation; always confirms.".to_string(),
            permission: PermissionLevel::Launch,
            confirmation: ConfirmationRequirement::Always,
            // Sees every key: asks every time, also in Full Access.
            action: ActionClass::Echo,
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "maxLength": automation_macros::MAX_NAME }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        name_to_learn(arguments).map(|_| ())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let name = name_to_learn(arguments)?;
        let name = if name.is_empty() {
            String::new()
        } else {
            format!(" and call it {name:?}")
        };
        Ok(format!(
            "Record your mouse and keyboard{name}? Passwords are left out; {} ends it",
            stop_keys()
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let name = name_to_learn(arguments)?;
        context.cancel.check()?;
        let receipt = self.port.record(&name, context.cancel)?;
        Ok(ToolResult {
            summary: receipt.detail,
            data: json!({ "name": name }),
            synthetic: receipt.synthetic,
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        _result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        Ok(Verification::unverified(
            "Automation records on its own and shows what it saved",
        ))
    }
}

fn name_of(arguments: &Value) -> Result<String> {
    let name = parse_args::<PlayMacroArgs>(arguments)?.name;
    automation_macros::clean_name(&name).map_err(CoreError::InvalidArguments)
}

pub(crate) struct PlayMacroTool {
    pub port: Arc<dyn MacroPort>,
}

impl Tool for PlayMacroTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "play_macro".to_string(),
            description: "Play a mouse and keyboard macro that the user recorded and named in Automation; always confirms.".to_string(),
            permission: PermissionLevel::Launch,
            confirmation: ConfirmationRequirement::Always,
            // Moves the mouse and types, like Echo: asks every time, also in Full Access.
            action: ActionClass::Echo,
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": automation_macros::MAX_NAME
                    }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        name_of(arguments).map(|_| ())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let found = self.port.find(&name_of(arguments)?)?;
        Ok(format!(
            "Play the macro {:?} ({})? It moves your mouse and types; Esc stops it",
            found.name, found.summary
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let name = name_of(arguments)?;
        context.cancel.check()?;
        let receipt = self.port.play(&name, context.cancel)?;
        Ok(ToolResult {
            summary: receipt.detail,
            data: json!({ "name": name }),
            synthetic: receipt.synthetic,
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        _result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        Ok(Verification::unverified(
            "Automation plays it on its own; what it did is not checked",
        ))
    }
}
