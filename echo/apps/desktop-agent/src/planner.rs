//! HTTP planners and their optional JSON configuration.
//!
//! The local planner is restricted to an HTTP endpoint on 127.0.0.1. The
//! Mistral planner is opt-in and reads its credential only from
//! `MISTRAL_API_KEY`; credentials are never included in errors or logs.

use crate::cloud::{claude_event, ClaudeEvent, CloudPlanner};
use crate::engine::{Engine, TwoModels};
use crate::settings::ModelSettings;
use crate::talk::{Said, Talk, CLOUD_LIMIT, LOCAL_LIMIT, SMALL_LIMIT};
use crate::{small, LinesPlanner, PlanContext, Planner, PlannerCancellation};
use ai_cli::Unblocked;
use data_encoding::BASE64;
use serde::Deserialize;
use serde_json::{json, Value};
use settings::ECHO_BIG_ENGINE_OFF;
use jarvis_settings::settings::Paths;
use std::env;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::time::{Duration, Instant};

pub const DEFAULT_LLAMA_MODEL: &str = "LFM 3 1.7B";
pub const DEFAULT_MISTRAL_MODEL: &str = "mistral-small-latest";
pub const DEFAULT_VISION_MODEL: &str = "Echo Vision 1";
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// A generous but finite cap on screen actions in one task.
pub const DEFAULT_MAX_ACTIONS: usize = 40;
/// The big model may have to be loaded first and writes slower.
const MIN_BIG_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const MISTRAL_URL: &str = "https://api.mistral.ai/v1/chat/completions";
const MAX_CONFIG_BYTES: u64 = 16 * 1024;
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const STREAM_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PlannerKind {
    #[default]
    Lines,
    Local,
    Mistral,
}

impl PlannerKind {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "lines" => Ok(Self::Lines),
            "local" => Ok(Self::Local),
            "mistral" => Ok(Self::Mistral),
            _ => Err("planner must be one of: lines, local, mistral".into()),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Local => "local",
            Self::Mistral => "mistral",
        }
    }
}

/// Settings accepted in `desktop-agent.json`. Unknown fields are rejected so
/// a credential cannot accidentally be stored in this file.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlannerConfig {
    pub planner: PlannerKind,
    /// The program or service that runs the model.
    pub engine: Engine,
    /// Empty means the engine's usual address.
    pub llama_url: String,
    pub llama_model: String,
    /// A second, bigger model for long requests.
    pub big: Option<BigModel>,
    /// Names and words this person often says, to help with misheard ones.
    pub words: Vec<String>,
    pub mistral_model: String,
    pub vision_url: Option<String>,
    pub vision_model: String,
    pub timeout_ms: u64,
    /// Maximum screen actions sent for one task before Echo stops.
    pub max_actions: usize,
    pub send_screenshots: bool,
    pub primary_send_screenshots: Option<bool>,
    /// Let the Mistral planner see the names and text of on-screen items.
    pub mistral_send_screen_text: bool,
    /// Let a cloud model picked as an engine see the names, text and picture
    /// of the screen.
    pub cloud_sees_screen: bool,
    /// Jarvis's local llama.cpp key file, filled in from Jarvis settings.
    #[serde(skip)]
    pub api_key_file: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct BigModel {
    pub engine: Engine,
    pub url: String,
    pub model: String,
}

impl Default for PlannerConfig {
    fn default() -> Self {
        Self {
            planner: PlannerKind::Lines,
            engine: Engine::default(),
            llama_url: String::new(),
            llama_model: DEFAULT_LLAMA_MODEL.into(),
            big: None,
            words: Vec::new(),
            mistral_model: DEFAULT_MISTRAL_MODEL.into(),
            vision_url: None,
            vision_model: DEFAULT_VISION_MODEL.into(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            max_actions: DEFAULT_MAX_ACTIONS,
            send_screenshots: false,
            primary_send_screenshots: None,
            mistral_send_screen_text: false,
            cloud_sees_screen: false,
            api_key_file: None,
        }
    }
}

impl PlannerConfig {
    /// Load an optional JSON file, then apply `DESKTOP_AGENT_*` overrides.
    /// An explicitly named file must exist; the default file may be absent.
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let (path, required) = if let Some(path) = path {
            (path.to_path_buf(), true)
        } else if let Some(path) = env::var_os("DESKTOP_AGENT_CONFIG") {
            (PathBuf::from(path), true)
        } else if let Some(path) = default_config_path() {
            (path, false)
        } else {
            (PathBuf::new(), false)
        };

        let mut config = if path.as_os_str().is_empty() {
            Self::default()
        } else {
            match File::open(&path) {
                Ok(file) => {
                    let mut bytes = Vec::new();
                    file.take(MAX_CONFIG_BYTES + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    if bytes.len() as u64 > MAX_CONFIG_BYTES {
                        return Err(format!("{} is larger than 16 KiB", path.display()));
                    }
                    serde_json::from_slice(&bytes)
                        .map_err(|error| format!("{}: invalid config: {error}", path.display()))?
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound && !required => {
                    Self::default()
                }
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
        };
        config.apply_env()?;
        config.validate()?;
        Ok(config)
    }

    pub fn from_env() -> Result<Self, String> {
        Self::load(None)
    }

    /// Apply the engine and models picked in Settings, which win over the file.
    pub fn with_settings(mut self, path: Option<&Path>) -> Result<Self, String> {
        let picked = ModelSettings::load(path)?;
        if let Some(engine) = picked.engine {
            self.planner = PlannerKind::Local;
            self.engine = Engine::parse(&engine)?;
            self.llama_url = picked.url;
            self.llama_model = picked.model;
        }
        match picked.big_engine.as_deref() {
            None => {}
            Some(ECHO_BIG_ENGINE_OFF) => self.big = None,
            Some(engine) => {
                self.big = Some(BigModel {
                    engine: Engine::parse(engine)?,
                    url: picked.big_url,
                    model: picked.big_model,
                });
            }
        }
        self.words.extend(picked.words);
        self.cloud_sees_screen |= picked.cloud_sees_screen;
        self.api_key_file = picked.api_key_file;
        self.validate()?;
        Ok(self)
    }

    /// Who receives the task and screen, as Echo's client reads a planner
    /// spec: "none" or "local" stays on this PC, anything else is named in its
    /// consent question. The client lowercases it and cuts at a colon.
    pub fn recipient(&self) -> String {
        let engines: Vec<(Engine, &str)> = match self.planner {
            PlannerKind::Lines => return "none".into(),
            PlannerKind::Mistral => return "mistral".into(),
            PlannerKind::Local => std::iter::once((self.engine, self.llama_url.as_str()))
                .chain(self.big.iter().map(|big| (big.engine, big.url.as_str())))
                .collect(),
        };
        let mut names: Vec<String> = Vec::new();
        for (engine, url) in engines.into_iter().filter(|(e, _)| e.is_cloud()) {
            let name = match engine {
                Engine::ClaudeCode | Engine::ClaudeApi => "anthropic".to_string(),
                Engine::Codex | Engine::OpenAiApi => "openai".to_string(),
                Engine::MistralApi => "mistral".to_string(),
                Engine::Cli => format!(
                    "the service behind {}",
                    url.split_whitespace().next().unwrap_or("your CLI")
                ),
                _ => url
                    .split_once("://")
                    .map_or(url, |(_, rest)| rest)
                    .split(['/', ':'])
                    .next()
                    .unwrap_or_default()
                    .to_string(),
            };
            let name = name.replace(':', " ");
            if !names.contains(&name) {
                names.push(name);
            }
        }
        match names.is_empty() {
            true => "local".into(),
            false => names.join(" and "),
        }
    }

    pub fn primary_send_screenshots(&self) -> bool {
        self.send_screenshots
            && self
                .primary_send_screenshots
                .unwrap_or(self.vision_url.is_none())
    }

    pub fn build(&self) -> Result<Box<dyn Planner>, String> {
        self.validate()?;
        let timeout = Duration::from_millis(self.timeout_ms);
        match self.planner {
            PlannerKind::Lines => Ok(Box::new(LinesPlanner)),
            PlannerKind::Local => {
                let small: Box<dyn Planner> = match self.engine.is_cloud() {
                    true => {
                        self.planner(self.engine, &self.llama_url, &self.llama_model, timeout)?
                    }
                    false => Box::new(self.local(
                        self.engine,
                        &self.llama_url,
                        &self.llama_model,
                        timeout,
                    )?),
                };
                let Some(big) = &self.big else {
                    return Ok(small);
                };
                let timeout = timeout.max(MIN_BIG_TIMEOUT);
                if big.engine.is_cloud() {
                    let big = self.planner(big.engine, &big.url, &big.model, timeout)?;
                    return Ok(Box::new(TwoModels::new(small, big)));
                }
                let mut big = self.local(big.engine, &big.url, &big.model, timeout)?;
                big.unload_after = true;
                Ok(Box::new(TwoModels::new(small, Box::new(big))))
            }
            PlannerKind::Mistral => Ok(Box::new(
                MistralPlanner::from_env_with_timeout(&self.mistral_model, timeout)?
                    .with_screenshots(self.primary_send_screenshots())
                    .with_screen_text(self.mistral_send_screen_text),
            )),
        }
    }

    fn planner(
        &self,
        engine: Engine,
        url: &str,
        model: &str,
        timeout: Duration,
    ) -> Result<Box<dyn Planner>, String> {
        if !engine.is_cloud() {
            return Ok(Box::new(self.local(engine, url, model, timeout)?));
        }
        let mut planner = CloudPlanner::new(engine, url, model, timeout)?;
        planner.sees_screen = self.cloud_sees_screen;
        planner.words = self.words.join(", ");
        Ok(Box::new(planner))
    }

    fn local(
        &self,
        engine: Engine,
        url: &str,
        model: &str,
        timeout: Duration,
    ) -> Result<LlamaServerPlanner, String> {
        let url = engine_url(engine, url)?;
        let model = if model.trim().is_empty() {
            engine.default_model().unwrap_or_default()
        } else {
            model
        };
        let mut planner = LlamaServerPlanner::with_timeout(url, model, timeout)?
            .with_screenshots(self.primary_send_screenshots());
        planner.engine = engine;
        planner.endpoint = engine.endpoint(planner.endpoint);
        planner.api_key = match engine.api_key()? {
            Some(key) => Some(key),
            None if engine == Engine::LlamaCpp => {
                read_local_key(self.api_key_file.as_deref())?
            }
            None => None,
        };
        planner.words = self.words.join(", ");
        // It works by name only; a model that sees the screen gets the full set
        // of commands. Gemma 4 12B kept pressing one key with the full set.
        if !self.primary_send_screenshots() {
            planner = planner.for_small_model();
            planner.any_name = self.vision_url.is_some();
        }
        Ok(planner)
    }

    fn apply_env(&mut self) -> Result<(), String> {
        if let Ok(value) = env::var("DESKTOP_AGENT_PLANNER") {
            self.planner = PlannerKind::parse(&value)?;
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_LLAMA_URL") {
            self.llama_url = value;
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_LLAMA_MODEL") {
            self.llama_model = value;
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_MISTRAL_MODEL") {
            self.mistral_model = value;
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_VISION_URL") {
            self.vision_url = Some(value);
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_VISION_MODEL") {
            self.vision_model = value;
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_TIMEOUT_MS") {
            self.timeout_ms = value
                .parse()
                .map_err(|_| "DESKTOP_AGENT_TIMEOUT_MS must be a positive integer".to_string())?;
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_MAX_ACTIONS") {
            self.max_actions = value
                .trim()
                .parse()
                .map_err(|_| "DESKTOP_AGENT_MAX_ACTIONS must be a positive integer".to_string())?;
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_SEND_SCREENSHOTS") {
            self.send_screenshots = match value.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => true,
                "0" | "false" | "no" | "off" => false,
                _ => return Err("DESKTOP_AGENT_SEND_SCREENSHOTS must be true or false".into()),
            };
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_PRIMARY_SEND_SCREENSHOTS") {
            self.primary_send_screenshots =
                Some(match value.trim().to_ascii_lowercase().as_str() {
                    "1" | "true" | "yes" | "on" => true,
                    "0" | "false" | "no" | "off" => false,
                    _ => {
                        return Err(
                            "DESKTOP_AGENT_PRIMARY_SEND_SCREENSHOTS must be true or false".into(),
                        )
                    }
                });
        }
        if let Ok(value) = env::var("DESKTOP_AGENT_MISTRAL_SEND_SCREEN_TEXT") {
            self.mistral_send_screen_text = match value.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => true,
                "0" | "false" | "no" | "off" => false,
                _ => {
                    return Err(
                        "DESKTOP_AGENT_MISTRAL_SEND_SCREEN_TEXT must be true or false".into(),
                    )
                }
            };
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        if self.timeout_ms == 0 {
            return Err("timeout_ms must be greater than zero".into());
        }
        if self.max_actions == 0 {
            return Err("max_actions must be greater than zero".into());
        }
        match self.planner {
            PlannerKind::Lines => {}
            PlannerKind::Local => {
                let timeout = Duration::from_millis(self.timeout_ms);
                self.planner(self.engine, &self.llama_url, &self.llama_model, timeout)?;
                if let Some(big) = &self.big {
                    self.planner(big.engine, &big.url, &big.model, timeout)
                        .map_err(|error| format!("big model: {error}"))?;
                }
            }
            PlannerKind::Mistral => validate_model(&self.mistral_model)?,
        }
        if let Some(url) = self.vision_url.as_deref() {
            local_endpoint(url, "vision")?;
            validate_model(&self.vision_model)?;
        }
        Ok(())
    }
}

/// `desktop-agent.json` beside Jarvis's settings file, so the agent starts
/// from the same settings folder as Jarvis. Falls back to the old Echo folder
/// when no per-user config folder can be found.
pub fn default_config_path() -> Option<PathBuf> {
    if let Ok(paths) = Paths::default_paths() {
        if let Some(dir) = paths.config_file.parent() {
            return Some(dir.join("desktop-agent.json"));
        }
    }
    env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(|home| {
            PathBuf::from(home)
                .join(".freefall")
                .join("desktop-agent.json")
        })
}

pub(crate) fn engine_url(engine: Engine, url: &str) -> Result<&str, String> {
    match url.trim() {
        "" => engine
            .default_url()
            .ok_or_else(|| "this engine needs an address, such as http://127.0.0.1:8080".into()),
        url => Ok(url),
    }
}

/// Any engine on this computer that speaks OpenAI's chat format. It has no
/// credential-bearing `Debug` output.
pub struct LlamaServerPlanner {
    endpoint: String,
    model: String,
    timeout: Duration,
    send_screenshots: bool,
    engine: Engine,
    api_key: Option<String>,
    words: String,
    /// Free the model's memory when a task ends.
    unload_after: bool,
    /// Clicks may name something that is not in the list, for the vision model.
    any_name: bool,
    talk: Talk,
}

impl LlamaServerPlanner {
    pub fn new(url: &str, model: &str) -> Result<Self, String> {
        Self::with_timeout(url, model, Duration::from_millis(DEFAULT_TIMEOUT_MS))
    }

    pub fn with_timeout(url: &str, model: &str, timeout: Duration) -> Result<Self, String> {
        if timeout.is_zero() {
            return Err("planner timeout must be greater than zero".into());
        }
        validate_model(model)?;
        Ok(Self {
            endpoint: local_endpoint(url, "planner")?,
            model: model.trim().to_string(),
            timeout,
            send_screenshots: false,
            engine: Engine::default(),
            api_key: None,
            words: String::new(),
            unload_after: false,
            any_name: false,
            // One picture may fill much of a small model's context.
            talk: Talk::new(LOCAL_LIMIT, 1),
        })
    }

    pub fn with_screenshots(mut self, enabled: bool) -> Self {
        self.send_screenshots = enabled;
        self
    }

    /// Short instructions and one command at a time, for a small model.
    pub fn for_small_model(mut self) -> Self {
        self.talk = Talk::new(SMALL_LIMIT, 1);
        self.talk.small = true;
        self
    }
}

impl LlamaServerPlanner {
    /// Asks the next question of the task's conversation. Without `stream`
    /// the reply comes in one piece.
    fn ask(
        &mut self,
        task: &str,
        context: &PlanContext,
        stream: Option<Stream<'_, '_>>,
    ) -> Result<String, String> {
        let mut extras = self.engine.extras();
        if self.talk.small && extras.get("grammar").is_some() {
            let names = context.elements.as_ref().filter(|_| !self.any_name);
            extras["grammar"] = json!(match context.question {
                true => small::ANSWER.to_string(),
                false => small::grammar(names),
            });
        }
        let server = Server {
            endpoint: &self.endpoint,
            model: &self.model,
            api_key: self.api_key.as_deref(),
            timeout: self.timeout,
            extras,
            whole_reply: !self.engine.runs_while_writing(),
        };
        let task = match self.words.as_str() {
            "" => task.to_string(),
            words => with_words(task, words),
        };
        server.ask(
            &mut self.talk,
            &task,
            context,
            self.send_screenshots,
            stream,
        )
    }
}

impl Planner for LlamaServerPlanner {
    fn plan(&mut self, task: &str) -> Result<String, String> {
        self.talk.clear();
        self.ask(task, &PlanContext::default(), None)
    }

    fn plan_with_context(&mut self, task: &str, context: &PlanContext) -> Result<String, String> {
        self.ask(task, context, None)
    }

    fn plan_stream(
        &mut self,
        task: &str,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        self.talk.clear();
        self.ask(task, &PlanContext::default(), Some((cancel, on_chunk)))
    }

    fn plan_stream_with_context(
        &mut self,
        task: &str,
        context: &PlanContext,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        self.ask(task, context, Some((cancel, on_chunk)))
    }

    fn may_start_early(&self, _task: &str) -> bool {
        !self.unload_after
    }

    fn finished(&mut self) {
        self.talk.clear();
        if self.unload_after {
            self.engine
                .unload(&self.endpoint, &self.model, self.api_key.as_deref());
        }
    }
}

/// Optional Mistral API planner. It has no credential-bearing `Debug` output.
pub struct MistralPlanner {
    endpoint: String,
    send_screen_text: bool,
    model: String,
    api_key: String,
    timeout: Duration,
    send_screenshots: bool,
    talk: Talk,
}

impl MistralPlanner {
    pub fn from_env(model: &str) -> Result<Self, String> {
        Self::from_env_with_timeout(model, Duration::from_millis(DEFAULT_TIMEOUT_MS))
    }

    pub(crate) fn from_env_with_timeout(model: &str, timeout: Duration) -> Result<Self, String> {
        if timeout.is_zero() {
            return Err("planner timeout must be greater than zero".into());
        }
        validate_model(model)?;
        let api_key = env::var("MISTRAL_API_KEY")
            .map_err(|_| "MISTRAL_API_KEY is required for the mistral planner".to_string())?;
        if api_key.trim().is_empty()
            || api_key.trim() != api_key
            || api_key.chars().any(|c| matches!(c, '\r' | '\n'))
        {
            return Err("MISTRAL_API_KEY must be a non-empty single-line value".into());
        }
        Ok(Self {
            endpoint: MISTRAL_URL.into(),
            send_screen_text: false,
            model: model.trim().to_string(),
            api_key,
            timeout,
            send_screenshots: false,
            talk: Talk::new(CLOUD_LIMIT, CLOUD_PICTURES),
        })
    }

    pub fn with_screenshots(mut self, enabled: bool) -> Self {
        self.send_screenshots = enabled;
        self
    }

    pub fn with_screen_text(mut self, enabled: bool) -> Self {
        self.send_screen_text = enabled;
        self
    }

    /// Every request with a context, streaming or not, must go through this.
    fn may_see(&self, context: &PlanContext) -> PlanContext {
        if self.send_screen_text {
            context.clone()
        } else {
            without_screen_text(context)
        }
    }
}

/// What a cloud planner may know by default: no item names or field contents,
/// and only whether earlier commands worked (their errors can quote names).
/// It can still use `click @"name"`, which is looked up on this computer.
pub(crate) fn without_screen_text(context: &PlanContext) -> PlanContext {
    PlanContext {
        elements: None,
        history: context
            .history
            .iter()
            .map(|result| result.split(':').next().unwrap_or_default().to_string())
            .collect(),
        ..context.clone()
    }
}

impl MistralPlanner {
    fn ask(
        &mut self,
        task: &str,
        context: &PlanContext,
        stream: Option<Stream<'_, '_>>,
    ) -> Result<String, String> {
        let context = self.may_see(context);
        let server = Server {
            endpoint: &self.endpoint,
            model: &self.model,
            api_key: Some(&self.api_key),
            timeout: self.timeout,
            extras: Value::Null,
            whole_reply: false,
        };
        server.ask(
            &mut self.talk,
            task,
            &context,
            self.send_screenshots,
            stream,
        )
    }
}

impl Planner for MistralPlanner {
    fn plan(&mut self, task: &str) -> Result<String, String> {
        self.talk.clear();
        self.ask(task, &PlanContext::default(), None)
    }

    fn plan_with_context(&mut self, task: &str, context: &PlanContext) -> Result<String, String> {
        self.ask(task, context, None)
    }

    fn plan_stream(
        &mut self,
        task: &str,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        self.talk.clear();
        self.ask(task, &PlanContext::default(), Some((cancel, on_chunk)))
    }

    fn plan_stream_with_context(
        &mut self,
        task: &str,
        context: &PlanContext,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        self.ask(task, context, Some((cancel, on_chunk)))
    }

    fn finished(&mut self) {
        self.talk.clear();
    }
}

pub(crate) const WORDS: &str = "\nNames and words this person often says: ";

pub(crate) fn with_words(task: &str, words: &str) -> String {
    format!("{task}{WORDS}{words}")
}

fn validate_model(model: &str) -> Result<(), String> {
    if model.trim().is_empty() {
        Err("planner model must not be empty".into())
    } else {
        Ok(())
    }
}

pub(crate) fn local_endpoint(url: &str, kind: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("local {kind} URL must use http://127.0.0.1"))?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let port = authority
        .strip_prefix("127.0.0.1")
        .ok_or_else(|| format!("local {kind} URL must use 127.0.0.1 only"))?;
    if !port.is_empty() {
        let port = port
            .strip_prefix(':')
            .ok_or_else(|| format!("local {kind} URL must use 127.0.0.1 only"))?;
        if port.is_empty() || port.parse::<u16>().ok().filter(|port| *port != 0).is_none() {
            return Err(format!("local {kind} URL has an invalid port"));
        }
    }
    if path.contains('?') || path.contains('#') {
        return Err(format!(
            "local {kind} URL must not contain a query or fragment"
        ));
    }
    let endpoint = match path.trim_end_matches('/') {
        "" => "v1/chat/completions",
        "v1/chat/completions" => "v1/chat/completions",
        _ => {
            return Err(format!(
                "local {kind} URL must be the server base or /v1/chat/completions"
            ))
        }
    };
    Ok(format!("http://{authority}/{endpoint}"))
}

/// The conversation in OpenAI's chat format, with its instructions.
fn chat_messages(said: &[Said], small: bool) -> Vec<Value> {
    let mut messages = Vec::new();
    if small {
        messages.push(json!({"role": "system", "content": small::system_prompt()}));
        for (question, answer) in small::EXAMPLES {
            messages.push(json!({"role": "user", "content": question}));
            messages.push(json!({"role": "assistant", "content": answer}));
        }
    } else {
        messages.push(json!({"role": "system", "content": crate::prompt::SYSTEM_PROMPT.as_str()}));
    }
    messages.extend(said.iter().map(|said| {
        let content = match &said.jpeg {
            Some(jpeg) => json!([
                {"type": "text", "text": said.text},
                {"type": "image_url", "image_url": {
                    "url": format!("data:image/jpeg;base64,{}", BASE64.encode(jpeg)),
                }},
            ]),
            None => json!(said.text),
        };
        json!({"role": if said.by_model { "assistant" } else { "user" }, "content": content})
    }));
    messages
}

/// Each picture of a conversation is sent, and paid for, with every question.
pub(crate) const CLOUD_PICTURES: usize = 4;

/// How to stop an answer, and who hears it while it is written.
type Stream<'a, 'b> = (
    &'a PlannerCancellation,
    &'a mut (dyn FnMut(&str) -> Result<(), String> + 'b),
);

/// One chat server and how to talk to it.
pub(crate) struct Server<'a> {
    pub endpoint: &'a str,
    pub model: &'a str,
    pub api_key: Option<&'a str>,
    pub timeout: Duration,
    /// Request fields beyond the common ones. Null leaves a common one out.
    pub extras: Value,
    /// Look at the reply only once it is whole, because it may hold thoughts.
    pub whole_reply: bool,
}

impl Server<'_> {
    pub(crate) fn ask(
        &self,
        talk: &mut Talk,
        task: &str,
        context: &PlanContext,
        picture: bool,
        stream: Option<Stream<'_, '_>>,
    ) -> Result<String, String> {
        let small = talk.small;
        match stream {
            Some((cancel, on_chunk)) => {
                talk.ask(task, context, picture, on_chunk, &mut |said, on_chunk| {
                    self.stream(chat_messages(said, small), cancel, on_chunk)
                })
            }
            None => talk.ask(task, context, picture, &mut |_| Ok(()), &mut |said, _| {
                self.complete(chat_messages(said, small))
            }),
        }
    }

    fn complete(&self, messages: Vec<Value>) -> Result<String, String> {
        complete_chat(
            self.endpoint,
            self.model,
            self.api_key,
            self.timeout,
            messages,
            600,
            &self.extras,
            "planner",
        )
        .and_then(without_thoughts)
    }

    pub(crate) fn stream(
        &self,
        messages: Vec<Value>,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        cancel.check()?;
        let attempt = if self.whole_reply {
            self.attempt(messages.clone(), cancel, &mut |_| Ok(()))?
        } else {
            self.attempt(messages.clone(), cancel, on_chunk)?
        };
        let text = match attempt {
            StreamAttempt::Streamed(text) if !self.whole_reply => return Ok(text),
            StreamAttempt::Streamed(text) | StreamAttempt::NotStreaming(text) => {
                without_thoughts(text)?
            }
            // It may also have been an extra field the server does not know.
            StreamAttempt::Fallback => Server {
                extras: Value::Null,
                ..*self
            }
            .complete(messages)?,
        };
        cancel.check()?;
        on_chunk(&text)?;
        Ok(text)
    }
}

/// Drops what a model wrote while thinking. A command it only considered must
/// never run.
pub(crate) fn without_thoughts(text: String) -> Result<String, String> {
    let reply = match text.rsplit_once("</think>") {
        Some((_, reply)) => reply,
        None if text.contains("<think>") => "",
        None => return Ok(text),
    };
    if reply.trim().is_empty() {
        return Err("planner returned thoughts but no commands; turn thinking off".into());
    }
    Ok(reply.to_string())
}

fn chat_body(
    model: &str,
    messages: Vec<Value>,
    max_tokens: u64,
    stream: bool,
    extras: &Value,
) -> Value {
    let mut body = json!({
        "model": model,
        "messages": messages,
        "temperature": 0,
        "max_tokens": max_tokens,
        "stream": stream,
    });
    for (key, value) in extras.as_object().into_iter().flatten() {
        body[key] = value.clone();
    }
    if let Some(body) = body.as_object_mut() {
        body.retain(|_, value| !value.is_null());
    }
    body
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn complete_chat(
    endpoint: &str,
    model: &str,
    api_key: Option<&str>,
    timeout: Duration,
    messages: Vec<Value>,
    max_tokens: u64,
    extras: &Value,
    kind: &str,
) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .timeout(timeout)
        .build();
    let body = chat_body(model, messages, max_tokens, false, extras);
    let mut request = agent
        .post(endpoint)
        .set("Accept", "application/json")
        .timeout(timeout);
    if let Some(key) = api_key {
        let authorization = format!("Bearer {key}");
        request = request.set("Authorization", &authorization);
    }
    let response = request
        .send_json(&body)
        .map_err(|error| request_error(error, kind))?;
    read_json_response(response, kind)
}

fn read_json_response(response: ureq::Response, kind: &str) -> Result<String, String> {
    if response.status() != 200 {
        return Err(format!("{kind} HTTP status {}", response.status()));
    }
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| format!("{kind} response read failed or timed out"))?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(format!("{kind} response is larger than 1 MiB"));
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{kind} returned bad JSON: {error}"))?;
    value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .filter(|content| !content.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{kind} response is missing choices[0].message.content"))
}

enum StreamAttempt {
    Streamed(String),
    NotStreaming(String),
    Fallback,
}

impl Server<'_> {
    fn attempt(
        &self,
        messages: Vec<Value>,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<StreamAttempt, String> {
        let timeout = self.timeout;
        let started = Instant::now();
        let body = chat_body(self.model, messages, 600, true, &self.extras);
        let mut request = stream_request(self.endpoint, timeout);
        if let Some(key) = self.api_key {
            let authorization = format!("Bearer {key}");
            request = request.set("Authorization", &authorization);
        }
        let response = match send(request, body, timeout, cancel)? {
            Ok(response) => response,
            Err(error) => match *error {
                ureq::Error::Status(status, _) if fallback_status(status) => {
                    return Ok(StreamAttempt::Fallback)
                }
                error => return Err(request_error(error, "planner")),
            },
        };
        if response.status() != 200 {
            if fallback_status(response.status()) {
                return Ok(StreamAttempt::Fallback);
            }
            return Err(format!("planner HTTP status {}", response.status()));
        }
        let is_sse = response
            .header("Content-Type")
            .map(|value| {
                value
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("text/event-stream")
            })
            .unwrap_or(false);
        if !is_sse {
            return read_json_response(response, "planner").map(StreamAttempt::NotStreaming);
        }
        let reader = Unblocked::new(response.into_reader());
        read_sse(reader, timeout, started, cancel, on_chunk).map(StreamAttempt::Streamed)
    }
}

/// Reads the local llama.cpp key Jarvis created beside its settings file.
/// The key file holds one line, written with a trailing newline.
pub(crate) fn read_local_key(path: Option<&Path>) -> Result<Option<String>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    let key = text.trim();
    if key.is_empty() {
        return Ok(None);
    }
    if key.lines().count() != 1 || key.chars().any(char::is_control) {
        return Err(format!(
            "{} must hold one API key on one line",
            path.display()
        ));
    }
    Ok(Some(key.to_string()))
}

pub(crate) fn stream_request(endpoint: &str, timeout: Duration) -> ureq::Request {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .build()
        .post(endpoint)
        .set("Accept", "text/event-stream")
}

/// Sends the request on a thread of its own: a model may think for seconds
/// before the first byte, and a stop must count during that time too.
pub(crate) fn send(
    request: ureq::Request,
    body: Value,
    timeout: Duration,
    cancel: &PlannerCancellation,
) -> Result<Result<ureq::Response, Box<ureq::Error>>, String> {
    let (sender, answer) = sync_channel(1);
    std::thread::spawn(move || {
        let _ = sender.send(request.send_json(body).map_err(Box::new));
    });
    let started = Instant::now();
    loop {
        cancel.check()?;
        match answer.recv_timeout(STREAM_POLL_INTERVAL) {
            Ok(result) => return Ok(result),
            Err(RecvTimeoutError::Timeout) if started.elapsed() < timeout => {}
            Err(_) => return Err("planner request failed or timed out".into()),
        }
    }
}

fn fallback_status(status: u16) -> bool {
    matches!(status, 400 | 404 | 405 | 415 | 501)
}

pub(crate) fn read_sse<R: Read>(
    reader: R,
    timeout: Duration,
    started: Instant,
    cancel: &PlannerCancellation,
    on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
) -> Result<String, String> {
    let mut reader = BufReader::new(reader.take(MAX_RESPONSE_BYTES + 1));
    let mut text = String::new();
    let mut data = String::new();
    let mut total_bytes = 0u64;
    let mut done = false;
    let mut line = Vec::new();
    loop {
        cancel.check()?;
        if started.elapsed() >= timeout {
            return Err("planner response read failed or timed out".into());
        }
        let eof = match reader.read_until(b'\n', &mut line) {
            Ok(0) => true,
            Ok(_) => false,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return Err("planner response read failed or timed out".into()),
        };
        cancel.check()?;
        if eof && line.is_empty() {
            break;
        }
        total_bytes += line.len() as u64;
        if total_bytes > MAX_RESPONSE_BYTES {
            return Err("planner response is larger than 1 MiB".into());
        }
        let line = String::from_utf8(std::mem::take(&mut line))
            .map_err(|_| "planner returned malformed SSE encoding".to_string())?;
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if !data.is_empty() {
                done = handle_sse_data(&data, &mut text, cancel, on_chunk)?;
                data.clear();
                if done {
                    break;
                }
            }
            continue;
        }
        if line.starts_with(':') {
            continue;
        }
        if let Some(value) = line.strip_prefix("data:") {
            data.push_str(value.strip_prefix(' ').unwrap_or(value));
            data.push('\n');
            continue;
        }
        if line.starts_with("event:") || line.starts_with("id:") || line.starts_with("retry:") {
            continue;
        }
        return Err("planner returned a malformed SSE line".into());
    }
    if !data.is_empty() && !done {
        done = handle_sse_data(&data, &mut text, cancel, on_chunk)?;
    }
    if !done {
        return Err("planner SSE ended before [DONE]".into());
    }
    if text.trim().is_empty() {
        return Err("planner SSE returned no content".into());
    }
    Ok(text)
}

fn handle_sse_data(
    data: &str,
    text: &mut String,
    cancel: &PlannerCancellation,
    on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
) -> Result<bool, String> {
    cancel.check()?;
    let data = data.trim_end_matches('\n');
    if data.trim() == "[DONE]" {
        return Ok(true);
    }
    let value: Value = serde_json::from_str(data)
        .map_err(|error| format!("planner returned malformed SSE data: {error}"))?;
    let content = match claude_event(&value)? {
        Some(ClaudeEvent::Done) => return Ok(true),
        Some(ClaudeEvent::Text(text)) => Some(text),
        None => value
            .pointer("/choices/0/delta/content")
            .or_else(|| value.pointer("/choices/0/message/content"))
            .and_then(Value::as_str),
    };
    if let Some(content) = content.filter(|content| !content.is_empty()) {
        cancel.check()?;
        if text.len() + content.len() > MAX_RESPONSE_BYTES as usize {
            return Err("planner response is larger than 1 MiB".into());
        }
        text.push_str(content);
        on_chunk(content)?;
    }
    Ok(false)
}

pub(crate) fn request_error(error: ureq::Error, kind: &str) -> String {
    match error {
        ureq::Error::Status(status, _) => {
            let why = match status {
                401 | 403 => ": the key was refused",
                402 => ": no credit left",
                404 => ": check the model's name",
                429 => ": too many requests, or no credit left",
                _ => "",
            };
            format!("{kind} HTTP status {status}{why}")
        }
        ureq::Error::Transport(transport) => match transport.kind() {
            ureq::ErrorKind::Io => format!("{kind} request failed or timed out"),
            error_kind => format!("{kind} request failed: {error_kind}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn max_actions_has_a_finite_default_and_rejects_zero() {
        let config: PlannerConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(config.max_actions, DEFAULT_MAX_ACTIONS);
        assert!(DEFAULT_MAX_ACTIONS > 0);
        let config: PlannerConfig = serde_json::from_str(r#"{"max_actions": 7}"#).unwrap();
        assert_eq!(config.max_actions, 7);
        let mut invalid = PlannerConfig::default();
        invalid.max_actions = 0;
        assert!(invalid.validate().unwrap_err().contains("max_actions"));
    }

    #[test]
    fn default_config_lives_beside_the_jarvis_settings_file() {
        let expected = Paths::default_paths()
            .unwrap()
            .config_file
            .parent()
            .unwrap()
            .join("desktop-agent.json");
        assert_eq!(default_config_path().unwrap(), expected);
    }

    /// The request body the Mistral planner sends for a screen with "Bob's invoice".
    fn sent(send_screen_text: bool, streaming: bool) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut planner = MistralPlanner {
            endpoint: format!("http://{}/", listener.local_addr().unwrap()),
            send_screen_text: false,
            model: "fake".into(),
            api_key: "fake".into(),
            timeout: Duration::from_secs(5),
            send_screenshots: false,
            talk: Talk::new(CLOUD_LIMIT, CLOUD_PICTURES),
        }
        .with_screen_text(send_screen_text);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            // The body ends with its last key, "temperature":0}.
            while !request.ends_with(b":0}") {
                let n = stream.read(&mut chunk).unwrap();
                assert!(n > 0, "request ended early");
                request.extend_from_slice(&chunk[..n]);
            }
            let body = r#"{"choices":[{"message":{"content":"done"}}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        let table = json!({
            "table": "t1", "frame_seq": 1, "frame": [400, 300],
            "elements": [{"n": 1, "role": "button", "title": "Bob's invoice",
                "x": 10, "y": 10, "w": 40, "h": 20}]
        });
        let context = PlanContext {
            elements: freefall_lines::elements::parse_table(table.as_object().unwrap()).ok(),
            history: vec!["c_1 failed: no Bob's invoice".into()],
            ..PlanContext::default()
        };
        assert!(context.elements.is_some());
        if streaming {
            let cancel = PlannerCancellation::new();
            planner
                .plan_stream_with_context("open mail", &context, &cancel, &mut |_| Ok(()))
                .unwrap();
        } else {
            planner.plan_with_context("open mail", &context).unwrap();
        }
        server.join().unwrap()
    }

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "desktop-agent-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn jarvis_settings_find_the_local_engine_key_file() {
        let dir = test_dir("settings-key");
        let dir = dir.as_path();
        let config_dir = dir.join("Jarvis");
        let models_dir = dir.join("models");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::create_dir_all(&models_dir).unwrap();
        let model = models_dir.join("Qwen3-0.6B-Q4_K_M.gguf");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.resize(1112, 0);
        std::fs::write(&model, bytes).unwrap();
        let key_file = config_dir.join("llama-api-key.txt");
        std::fs::write(&key_file, "local-test-key-0123456789abcdef\n").unwrap();
        let settings_path = config_dir.join("settings.json");
        std::fs::write(
            &settings_path,
            json!({
                "version": 1,
                "main_brain": "qwen3-0.6b",
                "models_dir": models_dir,
                "echo": {"enabled": true}
            })
            .to_string(),
        )
        .unwrap();
        let config = PlannerConfig::default()
            .with_settings(Some(&settings_path))
            .unwrap();
        assert_eq!(config.planner, PlannerKind::Local);
        assert_eq!(config.api_key_file.as_deref(), Some(key_file.as_path()));
        assert_eq!(
            read_local_key(config.api_key_file.as_deref()).unwrap(),
            Some("local-test-key-0123456789abcdef".to_string())
        );
    }

    #[test]
    fn local_key_file_missing_is_none_and_bad_files_are_clear() {
        let dir = test_dir("missing-key");
        let dir = dir.as_path();
        let missing = dir.join("missing.txt");
        assert_eq!(read_local_key(Some(&missing)).unwrap(), None);
        let key = dir.join("llama-api-key.txt");
        std::fs::write(&key, "  first-line-key \n").unwrap();
        assert_eq!(
            read_local_key(Some(&key)).unwrap(),
            Some("first-line-key".to_string())
        );
        std::fs::write(&key, "first\nsecond\n").unwrap();
        let error = read_local_key(Some(&key)).unwrap_err();
        assert!(error.contains("one API key on one line"), "{error}");
    }

    #[test]
    fn mistral_sees_no_screen_text_unless_the_owner_turns_it_on() {
        for streaming in [false, true] {
            let default = sent(PlannerConfig::default().mistral_send_screen_text, streaming);
            assert_eq!(default.contains(r#""stream":true"#), streaming);
            assert!(default.contains("open mail") && default.contains("c_1 failed"));
            assert!(!default.contains("invoice"), "{default}");
            assert!(sent(true, streaming).contains("Bob's invoice"));
        }
    }
}

#[cfg(test)]
mod recipient_tests {
    use super::*;

    #[test]
    fn only_engines_outside_this_pc_are_named() {
        let mut config = PlannerConfig {
            planner: PlannerKind::Local,
            ..PlannerConfig::default()
        };
        assert_eq!(config.recipient(), "local");
        config.big = Some(BigModel {
            engine: Engine::ClaudeCode,
            ..BigModel::default()
        });
        assert_eq!(config.recipient(), "anthropic");
        config.engine = Engine::OtherApi;
        config.llama_url = "https://openrouter.ai:443/api/v1".into();
        assert_eq!(config.recipient(), "openrouter.ai and anthropic");
        config.planner = PlannerKind::Mistral;
        assert_eq!(config.recipient(), "mistral");
        config.planner = PlannerKind::Lines;
        assert_eq!(config.recipient(), "none");
    }
}
