use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};

use crate::{
    action_log::UndoRecord,
    adapters::{
        DailyPort, EchoPort, EchoReceipt, LaunchReceipt, LauncherPort, MonitorMetric, MonitorPort,
        MonitorSample, SearchPort, SearchResult, UnavailableDaily, UnavailableEcho,
        UnavailableLauncher, UnavailableMonitor, UnavailableSearch, UnavailableVault, VaultPort,
        VaultSearchHit,
    },
    error::{CoreError, Result},
    macros::{MacroPort, PlayMacroTool, RecordMacroTool, UnavailableMacros},
    setups::{OpenSetupTool, SetupPort, UnavailableSetups},
    memory_tools::{MorningBriefTool, VaultForgetTool, VaultRememberTool, VaultTopicTool},
    security::{display_path, resolve_existing_path, resolve_new_path},
    tool::{
        ActionClass, ConfirmationRequirement, PermissionLevel, Tool, ToolContext, ToolDefinition,
        ToolRegistry, ToolResult, Verification, VerificationStatus,
    },
};

#[derive(Clone)]
pub struct ToolAdapters {
    pub search: Arc<dyn SearchPort>,
    pub monitor: Arc<dyn MonitorPort>,
    pub launcher: Arc<dyn LauncherPort>,
    pub vault: Arc<dyn VaultPort>,
    pub daily: Arc<dyn DailyPort>,
    pub echo: Arc<dyn EchoPort>,
    pub macros: Arc<dyn MacroPort>,
    pub setups: Arc<dyn SetupPort>,
}

impl Default for ToolAdapters {
    fn default() -> Self {
        Self {
            search: Arc::new(UnavailableSearch),
            monitor: Arc::new(UnavailableMonitor),
            launcher: Arc::new(UnavailableLauncher),
            vault: Arc::new(UnavailableVault),
            daily: Arc::new(UnavailableDaily),
            echo: Arc::new(UnavailableEcho),
            macros: Arc::new(UnavailableMacros),
            setups: Arc::new(UnavailableSetups),
        }
    }
}

impl ToolAdapters {
    pub fn new(
        search: Arc<dyn SearchPort>,
        monitor: Arc<dyn MonitorPort>,
        launcher: Arc<dyn LauncherPort>,
    ) -> Self {
        Self {
            search,
            monitor,
            launcher,
            vault: Arc::new(UnavailableVault),
            daily: Arc::new(UnavailableDaily),
            echo: Arc::new(UnavailableEcho),
            macros: Arc::new(UnavailableMacros),
            setups: Arc::new(UnavailableSetups),
        }
    }

    pub fn with_vault(mut self, vault: Arc<dyn VaultPort>) -> Self {
        self.vault = vault;
        self
    }

    pub fn with_daily(mut self, daily: Arc<dyn DailyPort>) -> Self {
        self.daily = daily;
        self
    }

    pub fn with_echo(mut self, echo: Arc<dyn EchoPort>) -> Self {
        self.echo = echo;
        self
    }

    pub fn with_macros(mut self, macros: Arc<dyn MacroPort>) -> Self {
        self.macros = macros;
        self
    }

    pub fn with_setups(mut self, setups: Arc<dyn SetupPort>) -> Self {
        self.setups = setups;
        self
    }
}

pub fn register_default_tools(registry: &mut ToolRegistry, adapters: &ToolAdapters) -> Result<()> {
    registry.register(Box::new(FileMetadataTool))?;
    registry.register(Box::new(CreateFolderTool))?;
    registry.register(Box::new(SearchTool {
        port: Arc::clone(&adapters.search),
    }))?;
    registry.register(Box::new(MonitorTool {
        port: Arc::clone(&adapters.monitor),
    }))?;
    registry.register(Box::new(OpenPathTool {
        port: Arc::clone(&adapters.launcher),
    }))?;
    registry.register(Box::new(VaultSearchTool {
        port: Arc::clone(&adapters.vault),
    }))?;
    registry.register(Box::new(VaultRememberTool {
        port: Arc::clone(&adapters.vault),
    }))?;
    registry.register(Box::new(VaultForgetTool {
        port: Arc::clone(&adapters.vault),
    }))?;
    registry.register(Box::new(VaultTopicTool {
        port: Arc::clone(&adapters.vault),
    }))?;
    registry.register(Box::new(MorningBriefTool {
        daily: Arc::clone(&adapters.daily),
        vault: Arc::clone(&adapters.vault),
    }))?;
    registry.register(Box::new(ScreenTaskTool {
        port: Arc::clone(&adapters.echo),
    }))?;
    registry.register(Box::new(StartEchoTool {
        port: Arc::clone(&adapters.echo),
    }))?;
    registry.register(Box::new(PlayMacroTool {
        port: Arc::clone(&adapters.macros),
    }))?;
    registry.register(Box::new(RecordMacroTool {
        port: Arc::clone(&adapters.macros),
    }))?;
    registry.register(Box::new(OpenSetupTool {
        port: Arc::clone(&adapters.setups),
    }))?;
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePathArgs {
    path: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
    #[serde(default = "default_search_limit")]
    limit: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MonitorArgs {
    metric: MonitorMetric,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScreenTaskArgs {
    task: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StartEchoArgs {}

fn default_search_limit() -> usize {
    5
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FileMetadataTool;

impl Tool for FileMetadataTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "file_metadata".to_string(),
            description: "Read metadata for one existing file or folder inside an allowed root.".to_string(),
            permission: PermissionLevel::Read,
            confirmation: ConfirmationRequirement::Never,
            action: ActionClass::ReadOnly,
            parameters: path_schema(),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        parse_path_args(arguments).map(|_| ())
    }

    fn validate_context(
        &self,
        arguments: &Value,
        context: &ToolContext<'_>,
    ) -> Result<()> {
        let args = parse_path_args(arguments)?;
        resolve_existing_path(Path::new(&args.path), context.allowed_roots).map(|_| ())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let args = parse_path_args(arguments)?;
        Ok(format!(
            "Inspect metadata for {}",
            display_path(Path::new(&args.path))
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let args = parse_path_args(arguments)?;
        let path = resolve_existing_path(Path::new(&args.path), context.allowed_roots)?;
        context.cancel.check()?;
        let metadata = fs::metadata(&path)
            .map_err(|error| CoreError::ToolFailed(format!("Metadata read failed: {error}")))?;
        let modified_unix_ms = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        let kind = if metadata.is_dir() { "folder" } else { "file" };
        let shown_path = display_path(&path);
        Ok(ToolResult {
            summary: format!(
                "Inspected {kind} {shown_path}: {} bytes",
                metadata.len()
            ),
            data: json!({
                "path": shown_path,
                "size_bytes": metadata.len(),
                "is_directory": metadata.is_dir(),
                "modified_unix_ms": modified_unix_ms,
            }),
            synthetic: false,
        })
    }

    fn verify(
        &self,
        arguments: &Value,
        result: &ToolResult,
        context: &ToolContext<'_>,
    ) -> Result<Verification> {
        let args = parse_path_args(arguments)?;
        let path = match resolve_existing_path(Path::new(&args.path), context.allowed_roots) {
            Ok(path) => path,
            Err(_) => {
                return Ok(Verification::failed(
                    "The inspected path disappeared or became invalid during verification",
                ))
            }
        };
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => {
                return Ok(Verification::failed(
                    "The inspected path could not be read during verification",
                ))
            }
        };
        let unchanged = result.data.get("size_bytes").and_then(Value::as_u64) == Some(metadata.len())
            && result.data.get("is_directory").and_then(Value::as_bool)
                == Some(metadata.is_dir());
        if unchanged {
            Ok(Verification::verified(
                "The path remained present with the same size and type; metadata freshness is point-in-time",
            ))
        } else {
            Ok(Verification::failed(
                "The path changed size or type during metadata inspection",
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CreateFolderTool;

impl Tool for CreateFolderTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "create_folder".to_string(),
            description: "Create one new folder inside an allowed root; always requires confirmation.".to_string(),
            permission: PermissionLevel::Write,
            confirmation: ConfirmationRequirement::Always,
            action: ActionClass::FileChange,
            parameters: path_schema(),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        parse_path_args(arguments).map(|_| ())
    }

    fn validate_context(
        &self,
        arguments: &Value,
        context: &ToolContext<'_>,
    ) -> Result<()> {
        let args = parse_path_args(arguments)?;
        resolve_new_path(Path::new(&args.path), context.allowed_roots).map(|_| ())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let args = parse_path_args(arguments)?;
        Ok(format!(
            "Create one folder at {}",
            display_path(Path::new(&args.path))
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let args = parse_path_args(arguments)?;
        let path = resolve_new_path(Path::new(&args.path), context.allowed_roots)?;
        context.cancel.check()?;
        fs::create_dir(&path)
            .map_err(|error| CoreError::ToolFailed(format!("Folder creation failed: {error}")))?;
        let shown_path = display_path(&path);
        Ok(ToolResult {
            summary: format!("Created folder {shown_path}"),
            data: json!({ "path": shown_path, "is_directory": true }),
            synthetic: false,
        })
    }

    fn verify(
        &self,
        arguments: &Value,
        _result: &ToolResult,
        context: &ToolContext<'_>,
    ) -> Result<Verification> {
        let args = parse_path_args(arguments)?;
        match resolve_existing_path(Path::new(&args.path), context.allowed_roots) {
            Ok(path) if fs::metadata(&path).map(|metadata| metadata.is_dir()).unwrap_or(false) => {
                Ok(Verification::verified(format!(
                    "Verified that {} exists and is a folder",
                    display_path(&path)
                )))
            }
            Ok(path) => Ok(Verification::failed(format!(
                "{} exists but is not a folder",
                display_path(&path)
            ))),
            Err(_) => Ok(Verification::failed(
                "The new folder could not be verified after creation",
            )),
        }
    }

    fn undo_action(
        &self,
        arguments: &Value,
        _result: &ToolResult,
        verification: &Verification,
        context: &ToolContext<'_>,
    ) -> Result<Option<UndoRecord>> {
        if verification.status != VerificationStatus::Verified {
            return Ok(None);
        }
        let args = parse_path_args(arguments)?;
        let path = resolve_existing_path(Path::new(&args.path), context.allowed_roots)?;
        Ok(Some(UndoRecord::RemoveCreatedFolder { path }))
    }
}

pub struct SearchTool {
    port: Arc<dyn SearchPort>,
}

impl Tool for SearchTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "search".to_string(),
            description: "Query the connected LyfeOS Search port without activating results.".to_string(),
            permission: PermissionLevel::Read,
            confirmation: ConfirmationRequirement::Never,
            action: ActionClass::ReadOnly,
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "minLength": 1, "maxLength": 512 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20, "default": 5 }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        let args = parse_args::<SearchArgs>(arguments)?;
        validate_query(&args.query)?;
        if !(1..=20).contains(&args.limit) {
            return Err(CoreError::InvalidArguments(
                "Search limit must be between 1 and 20".to_string(),
            ));
        }
        Ok(())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let args = parse_args::<SearchArgs>(arguments)?;
        Ok(format!(
            "Search for '{}' with limit {}",
            args.query, args.limit
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let args = parse_args::<SearchArgs>(arguments)?;
        self.validate_arguments(arguments)?;
        context.cancel.check()?;
        let mut results = self
            .port
            .search(&args.query, args.limit, context.cancel)?;
        for result in &mut results {
            if let Some(path) = &result.path {
                result.path = Some(PathBuf::from(display_path(path)));
            }
        }
        context.cancel.check()?;
        if results.iter().any(|result| result.id.trim().is_empty()) {
            return Err(CoreError::ToolFailed(
                "Search adapter returned a result with an empty ID".to_string(),
            ));
        }
        let count = results.len();
        let synthetic = self.port.is_synthetic();
        let summary = match (synthetic, count) {
            (true, 0) => "Synthetic Search returned no results".to_string(),
            (true, _) => format!("Synthetic Search returned {count} result(s); nothing was opened"),
            (false, 0) => "Search returned no results".to_string(),
            (false, _) => format!("Search returned {count} result(s); nothing was opened"),
        };
        Ok(ToolResult {
            summary,
            data: json!({ "results": results, "synthetic": synthetic }),
            synthetic,
        })
    }

    fn verify(
        &self,
        arguments: &Value,
        result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        let args = parse_args::<SearchArgs>(arguments)?;
        let results: Vec<SearchResult> = serde_json::from_value(
            result
                .data
                .get("results")
                .cloned()
                .ok_or_else(|| CoreError::VerificationFailed("Search results are missing".to_string()))?,
        )
        .map_err(|error| CoreError::VerificationFailed(format!("Invalid Search results: {error}")))?;
        if results.len() > args.limit || results.iter().any(|result| result.id.trim().is_empty()) {
            return Ok(Verification::failed(
                "Search results exceeded the limit or contained invalid identities",
            ));
        }
        Ok(Verification::verified(format!(
            "Validated {} structured result(s); no activation was performed",
            results.len()
        )))
    }
}

pub struct VaultSearchTool {
    port: Arc<dyn VaultPort>,
}

impl Tool for VaultSearchTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "vault_search".to_string(),
            description: "Search local Notepad Markdown notes read-only and return note names as sources.".to_string(),
            permission: PermissionLevel::Read,
            confirmation: ConfirmationRequirement::Never,
            action: ActionClass::ReadOnly,
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "minLength": 1, "maxLength": 512 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20, "default": 5 }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        let args = parse_args::<SearchArgs>(arguments)?;
        validate_query(&args.query)?;
        if !(1..=20).contains(&args.limit) {
            return Err(CoreError::InvalidArguments(
                "Vault search limit must be between 1 and 20".to_string(),
            ));
        }
        Ok(())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let args = parse_args::<SearchArgs>(arguments)?;
        Ok(format!(
            "Search local Notepad notes for '{}' with limit {}",
            args.query, args.limit
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let args = parse_args::<SearchArgs>(arguments)?;
        self.validate_arguments(arguments)?;
        context.cancel.check()?;
        let results = self
            .port
            .search(&args.query, args.limit, context.cancel)?;
        context.cancel.check()?;
        if results.len() > args.limit
            || results.iter().any(|result| {
                result.title.trim().is_empty() || result.rel_path.trim().is_empty()
            })
        {
            return Err(CoreError::ToolFailed(
                "Vault adapter returned invalid note sources".to_string(),
            ));
        }
        let count = results.len();
        let synthetic = self.port.is_synthetic();
        let sources = results
            .iter()
            .map(|result| format!("{} ({})", result.title, result.rel_path))
            .collect::<Vec<_>>()
            .join("; ");
        let prefix = if synthetic { "Synthetic vault" } else { "Local Notepad vault" };
        let summary = if results.is_empty() {
            format!("{prefix} found no matching notes")
        } else {
            format!("{prefix} found {count} note(s). Sources: {sources}")
        };
        Ok(ToolResult {
            summary,
            data: json!({ "sources": results, "synthetic": synthetic }),
            synthetic,
        })
    }

    fn verify(
        &self,
        arguments: &Value,
        result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        let args = parse_args::<SearchArgs>(arguments)?;
        let sources: Vec<VaultSearchHit> = serde_json::from_value(
            result
                .data
                .get("sources")
                .cloned()
                .ok_or_else(|| CoreError::VerificationFailed("Vault sources are missing".to_string()))?,
        )
        .map_err(|error| CoreError::VerificationFailed(format!("Invalid vault sources: {error}")))?;
        if sources.len() > args.limit
            || sources.iter().any(|source| {
                source.title.trim().is_empty() || source.rel_path.trim().is_empty()
            })
        {
            return Ok(Verification::failed(
                "Vault sources exceeded the limit or contained invalid note names",
            ));
        }
        if result.synthetic || self.port.is_synthetic() {
            Ok(Verification::unverified(
                "Synthetic vault sources were schema-valid; no local notes were searched",
            ))
        } else {
            Ok(Verification::verified(format!(
                "Validated {} local note source(s); no write tool was called",
                sources.len()
            )))
        }
    }
}

pub struct MonitorTool {
    port: Arc<dyn MonitorPort>,
}

impl Tool for MonitorTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "monitor".to_string(),
            description: "Read one fresh latest-sample value from the connected Monitor port.".to_string(),
            permission: PermissionLevel::Read,
            confirmation: ConfirmationRequirement::Never,
            action: ActionClass::ReadOnly,
            parameters: json!({
                "type": "object",
                "properties": {
                    "metric": { "type": "string", "enum": ["cpu", "memory", "gpu"] }
                },
                "required": ["metric"],
                "additionalProperties": false
            }),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        parse_args::<MonitorArgs>(arguments).map(|_| ())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let args = parse_args::<MonitorArgs>(arguments)?;
        Ok(format!("Read the latest {} sample", args.metric.as_str()))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let args = parse_args::<MonitorArgs>(arguments)?;
        context.cancel.check()?;
        let sample = self.port.latest(args.metric, context.cancel)?;
        context.cancel.check()?;
        validate_sample(&sample)?;
        let synthetic = self.port.is_synthetic() || sample.synthetic;
        let prefix = if synthetic { "Synthetic Monitor" } else { "Monitor" };
        Ok(ToolResult {
            summary: format!(
                "{prefix} latest {}: {} {}",
                sample.metric.as_str(),
                sample.value,
                sample.unit
            ),
            data: serde_json::to_value(&sample)
                .map_err(|error| CoreError::Internal(format!("Cannot encode Monitor sample: {error}")))?,
            synthetic,
        })
    }

    fn verify(
        &self,
        arguments: &Value,
        result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        let args = parse_args::<MonitorArgs>(arguments)?;
        let sample: MonitorSample = serde_json::from_value(result.data.clone())
            .map_err(|error| CoreError::VerificationFailed(format!("Invalid Monitor sample: {error}")))?;
        validate_sample(&sample)?;
        if sample.metric != args.metric {
            return Ok(Verification::failed("Monitor returned the wrong metric"));
        }
        let now = unix_time_ms();
        if sample.captured_unix_ms > now.saturating_add(5_000)
            || now.saturating_sub(sample.captured_unix_ms) > 10_000
        {
            return Ok(Verification::failed("Monitor sample is stale or from the future"));
        }
        if sample.synthetic || result.synthetic {
            Ok(Verification::unverified(
                "Synthetic sample accepted for demonstration; no sensor was measured",
            ))
        } else {
            Ok(Verification::unverified(
                "Sample is fresh and schema-valid; sensor accuracy was not independently verified",
            ))
        }
    }
}

pub struct ScreenTaskTool {
    port: Arc<dyn EchoPort>,
}

impl Tool for ScreenTaskTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "screen_task".to_string(),
            description: "Ask Echo to handle a click, typing, app-search, inbox or form task in Guide mode; always confirms and never enables Drive.".to_string(),
            permission: PermissionLevel::Launch,
            confirmation: ConfirmationRequirement::Always,
            action: ActionClass::Echo,
            parameters: json!({
                "type": "object",
                "properties": {
                    "task": { "type": "string", "minLength": 1, "maxLength": 4096 }
                },
                "required": ["task"],
                "additionalProperties": false
            }),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        parse_screen_task_args(arguments).map(|_| ())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let args = parse_screen_task_args(arguments)?;
        Ok(format!(
            "I'll ask Echo to handle this screen task in Guide mode: {:?}. Echo keeps its own confirmations and Esc-twice kill; JARVIS cannot enable Drive",
            args.task
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let args = parse_screen_task_args(arguments)?;
        context.cancel.check()?;
        let receipt = self.port.run_task(&args.task, context.cancel)?;
        context.cancel.check()?;
        if receipt.task_id.trim().is_empty() || receipt.task_id.len() > 128 {
            return Err(CoreError::ToolFailed(
                "Echo returned an invalid task ID".to_string(),
            ));
        }
        let synthetic = self.port.is_synthetic() || receipt.synthetic;
        let suffix = if receipt.outcome.as_deref() == Some("needs_input") {
            "; Echo needs input before acting"
        } else {
            ""
        };
        Ok(ToolResult {
            summary: format!(
                "handed to Echo in Guide mode (task {}){suffix}",
                receipt.task_id
            ),
            data: json!({ "receipt": receipt, "mode": "guide" }),
            synthetic,
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        let receipt: EchoReceipt = serde_json::from_value(
            result
                .data
                .get("receipt")
                .cloned()
                .ok_or_else(|| CoreError::VerificationFailed("Echo receipt is missing".to_string()))?,
        )
        .map_err(|error| CoreError::VerificationFailed(format!("Invalid Echo receipt: {error}")))?;
        if receipt.task_id.trim().is_empty() || receipt.task_id.len() > 128
            || result.data.get("mode").and_then(Value::as_str) != Some("guide")
            || receipt.outcome.as_ref().is_some_and(|outcome| {
                outcome.is_empty() || outcome.len() > 256 || outcome.chars().any(char::is_control)
            })
        {
            return Ok(Verification::failed("Echo returned an invalid handoff receipt"));
        }
        if receipt.outcome.as_deref() == Some("needs_input") {
            Ok(Verification::unverified(format!(
                "Echo acknowledged task {} and needs input; no screen action is claimed",
                receipt.task_id
            )))
        } else {
            Ok(Verification::unverified(format!(
                "Echo acknowledged handoff task {}; the screen outcome is not verified",
                receipt.task_id
            )))
        }
    }
}

pub struct StartEchoTool {
    port: Arc<dyn EchoPort>,
}

impl Tool for StartEchoTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "start_echo".to_string(),
            description: "Start Echo per-user after a confirmed not-running report; never auto-starts or changes Drive.".to_string(),
            permission: PermissionLevel::Launch,
            confirmation: ConfirmationRequirement::Always,
            action: ActionClass::Echo,
            parameters: json!({
                "type": "object",
                "properties": {},
                "required": [],
                "additionalProperties": false
            }),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        parse_args::<StartEchoArgs>(arguments).map(|_| ())
    }

    fn validate_context(
        &self,
        _arguments: &Value,
        _context: &ToolContext<'_>,
    ) -> Result<()> {
        if self.port.can_start() {
            Ok(())
        } else {
            Err(CoreError::ToolUnavailable(
                "Echo is not running; start it per-user yourself or configure --echo-executable, then retry".to_string(),
            ))
        }
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        parse_args::<StartEchoArgs>(arguments)?;
        Ok("Echo is not running. Start Echo per-user with its own Guide, Drive and Esc-twice settings unchanged? Repeat the screen request after Echo is ready".to_string())
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        parse_args::<StartEchoArgs>(arguments)?;
        context.cancel.check()?;
        let receipt = self.port.start(context.cancel)?;
        validate_receipt(&receipt)?;
        let summary = if receipt.synthetic {
            "Synthetic Echo start recorded; no process was started; repeat the screen request only after Echo is actually ready".to_string()
        } else {
            "Echo start requested for the current user; repeat the screen request when Echo is ready".to_string()
        };
        Ok(ToolResult {
            summary,
            data: json!({ "receipt": receipt }),
            synthetic: receipt.synthetic,
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        let receipt: LaunchReceipt = serde_json::from_value(
            result
                .data
                .get("receipt")
                .cloned()
                .ok_or_else(|| CoreError::VerificationFailed("Echo start receipt is missing".to_string()))?,
        )
        .map_err(|error| CoreError::VerificationFailed(format!("Invalid Echo start receipt: {error}")))?;
        validate_receipt(&receipt)?;
        Ok(Verification::unverified(
            "Start receipt only; Echo readiness, window state and Guide/Drive settings were not verified",
        ))
    }
}

pub struct OpenPathTool {
    port: Arc<dyn LauncherPort>,
}

impl Tool for OpenPathTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "open_path".to_string(),
            description: "Ask the connected launcher to open an allowed existing path; always requires confirmation.".to_string(),
            permission: PermissionLevel::Launch,
            confirmation: ConfirmationRequirement::Always,
            action: ActionClass::Launch,
            parameters: path_schema(),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        parse_path_args(arguments).map(|_| ())
    }

    fn validate_context(
        &self,
        arguments: &Value,
        context: &ToolContext<'_>,
    ) -> Result<()> {
        let args = parse_path_args(arguments)?;
        resolve_existing_path(Path::new(&args.path), context.allowed_roots).map(|_| ())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        let args = parse_path_args(arguments)?;
        Ok(format!(
            "Open existing path {}",
            display_path(Path::new(&args.path))
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let args = parse_path_args(arguments)?;
        let path = resolve_existing_path(Path::new(&args.path), context.allowed_roots)?;
        context.cancel.check()?;
        let receipt = self.port.open(&path, context.cancel)?;
        validate_receipt(&receipt)?;
        let shown_path = display_path(&path);
        let summary = if receipt.synthetic {
            format!("Synthetic launcher recorded {shown_path}")
        } else {
            format!("Launcher accepted {shown_path}; window state is unknown")
        };
        Ok(ToolResult {
            summary,
            data: json!({ "path": shown_path, "receipt": receipt }),
            synthetic: receipt.synthetic,
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        let receipt: LaunchReceipt = serde_json::from_value(
            result
                .data
                .get("receipt")
                .cloned()
                .ok_or_else(|| CoreError::VerificationFailed("Launch receipt is missing".to_string()))?,
        )
        .map_err(|error| CoreError::VerificationFailed(format!("Invalid launch receipt: {error}")))?;
        validate_receipt(&receipt)?;
        Ok(Verification::unverified(
            "A launcher receipt was returned; no window or process postcondition is available",
        ))
    }
}

pub(crate) fn parse_args<T: DeserializeOwned>(arguments: &Value) -> Result<T> {
    serde_json::from_value(arguments.clone())
        .map_err(|error| CoreError::InvalidArguments(format!("Invalid tool arguments: {error}")))
}

fn parse_screen_task_args(arguments: &Value) -> Result<ScreenTaskArgs> {
    let args = parse_args::<ScreenTaskArgs>(arguments)?;
    if args.task.trim().is_empty()
        || args.task.chars().count() > 4096
        || args.task.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidArguments(
            "Echo screen task must be 1..=4096 non-control characters".to_string(),
        ));
    }
    Ok(args)
}

fn parse_path_args(arguments: &Value) -> Result<FilePathArgs> {
    let args = parse_args::<FilePathArgs>(arguments)?;
    if args.path.trim().is_empty()
        || args.path.chars().count() > 4096
        || args.path.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidArguments(
            "Path must be 1..=4096 non-control characters".to_string(),
        ));
    }
    Ok(args)
}

fn path_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "maxLength": 4096 }
        },
        "required": ["path"],
        "additionalProperties": false
    })
}

pub(crate) fn validate_query(query: &str) -> Result<()> {
    if query.trim().is_empty()
        || query.chars().count() > 512
        || query.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidArguments(
            "Search query must be 1..=512 non-control characters".to_string(),
        ));
    }
    Ok(())
}

fn validate_sample(sample: &MonitorSample) -> Result<()> {
    if !sample.value.is_finite()
        || sample.value < 0.0
        || sample.unit.trim().is_empty()
        || sample.unit.len() > 32
        || sample.unit.chars().any(char::is_control)
    {
        return Err(CoreError::ToolFailed(
            "Monitor adapter returned an invalid sample".to_string(),
        ));
    }
    Ok(())
}

fn validate_receipt(receipt: &LaunchReceipt) -> Result<()> {
    if receipt.detail.trim().is_empty() || receipt.detail.len() > 1024 {
        return Err(CoreError::ToolFailed(
            "Launcher returned an invalid receipt".to_string(),
        ));
    }
    Ok(())
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}
