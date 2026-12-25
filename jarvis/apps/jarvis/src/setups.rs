//! Opens a setup that the user saved in Workspaces. JARVIS only hands over the
//! name: Workspaces starts the apps and shows what worked.

use std::{path::PathBuf, process::Command, sync::Arc};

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

const MAX_NAME: usize = 200;

pub trait SetupPort: Send + Sync {
    /// The setup's own spelling, or an error that lists the names there are.
    fn find(&self, name: &str) -> Result<String>;

    fn open(&self, name: &str, cancel: &CancelToken) -> Result<LaunchReceipt>;
}

#[derive(Debug, Default)]
pub struct UnavailableSetups;

fn not_connected<T>() -> Result<T> {
    Err(CoreError::ToolUnavailable(
        "Workspaces is not connected, so there are no setups to open".to_string(),
    ))
}

impl SetupPort for UnavailableSetups {
    fn find(&self, _name: &str) -> Result<String> {
        not_connected()
    }

    fn open(&self, _name: &str, _cancel: &CancelToken) -> Result<LaunchReceipt> {
        not_connected()
    }
}

/// Where Workspaces keeps its setups. `None` without a Windows user profile.
pub fn default_folder() -> Option<PathBuf> {
    workspaces_core::default_folder().ok()
}

/// The setups in the user's own folder, opened by the installed Workspaces app.
#[derive(Clone, Debug)]
pub struct LocalSetups {
    folder: PathBuf,
    program: PathBuf,
}

impl LocalSetups {
    pub fn new(folder: PathBuf, program: PathBuf) -> Self {
        Self { folder, program }
    }

    pub fn for_user() -> Option<Self> {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        let program = local.join("Programs/LyfeOS/workspaces/launch.exe");
        local
            .is_absolute()
            .then_some(Self::new(default_folder()?, program))
    }

    pub fn names(&self) -> Vec<String> {
        workspaces_core::setup_names(&self.folder)
    }

    /// Asks Workspaces to open `name`. Its window says what worked.
    pub fn start(&self, name: &str) -> Result<()> {
        Command::new(&self.program)
            .args(["--open", name])
            .spawn()
            .map(|_| ())
            .map_err(|error| {
                CoreError::ToolFailed(format!(
                    "Workspaces did not start; is it installed? {error}"
                ))
            })
    }
}

impl SetupPort for LocalSetups {
    fn find(&self, name: &str) -> Result<String> {
        let names = self.names();
        let wanted = name.trim().to_lowercase();
        if let Some(found) = names.iter().find(|name| name.to_lowercase() == wanted) {
            return Ok(found.clone());
        }
        Err(CoreError::ToolFailed(if names.is_empty() {
            "There are no setups yet; save one in Workspaces first".to_string()
        } else {
            let some: Vec<_> = names.into_iter().take(10).collect();
            format!(
                "There is no setup called {name}; the saved ones are: {}",
                some.join(", ")
            )
        }))
    }

    fn open(&self, name: &str, cancel: &CancelToken) -> Result<LaunchReceipt> {
        let found = self.find(name)?;
        cancel.check()?;
        self.start(&found)?;
        Ok(LaunchReceipt {
            detail: format!("Workspaces was asked to open {found}"),
            synthetic: false,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenSetupArgs {
    name: String,
}

fn name_of(arguments: &Value) -> Result<String> {
    let name = parse_args::<OpenSetupArgs>(arguments)?.name;
    let name = name.trim();
    if name.is_empty() || name.len() > MAX_NAME || name.contains(char::is_control) {
        return Err(CoreError::InvalidArguments(
            "a setup needs a short name".to_string(),
        ));
    }
    Ok(name.to_string())
}

pub(crate) struct OpenSetupTool {
    pub port: Arc<dyn SetupPort>,
}

impl Tool for OpenSetupTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "open_setup".to_string(),
            description: "Open a setup that the user saved and named in Workspaces: its apps, files and web pages, with every window in place; always confirms.".to_string(),
            permission: PermissionLevel::Launch,
            confirmation: ConfirmationRequirement::Always,
            // Starts several apps at once: asks every time, also in Full Access.
            action: ActionClass::Echo,
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "minLength": 1, "maxLength": MAX_NAME }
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
            "Open the setup {found:?}? It starts its apps and moves your windows; Undo in Workspaces puts the windows back"
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let name = name_of(arguments)?;
        context.cancel.check()?;
        let receipt = self.port.open(&name, context.cancel)?;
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
            "Workspaces opens it on its own; its window shows what worked",
        ))
    }
}
