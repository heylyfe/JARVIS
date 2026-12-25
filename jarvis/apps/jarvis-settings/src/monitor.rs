//! The live Monitor: context left, VRAM, power draw, RAM and the loaded
//! model, with high-water warnings. Hardware and engine values come through
//! small traits so tests can use fake sources; real readings come from
//! `hardware.rs`, llama-server's own `/props` + `/slots`, and the existing
//! per-process GPU memory counters.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::hardware::{HardwareReadout, HardwareSource, SystemHardware};
use crate::settings::MonitorConfig;
use crate::storage::human_bytes;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct Thresholds {
    pub vram_warn_percent: u8,
    pub context_warn_percent: u8,
}

impl From<&MonitorConfig> for Thresholds {
    fn from(config: &MonitorConfig) -> Self {
        Self {
            vram_warn_percent: config.vram_warn_percent,
            context_warn_percent: config.context_warn_percent,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct ContextReadout {
    /// True only when the engine reported current context use.
    pub reported: bool,
    pub engine_id: Option<String>,
    pub engine_name: Option<String>,
    pub model: Option<String>,
    pub total_tokens: Option<u64>,
    pub used_tokens: Option<u64>,
    pub left_tokens: Option<u64>,
    pub percent_used: Option<f64>,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct EngineVram {
    pub id: String,
    pub name: String,
    pub pid: Option<u32>,
    pub used_bytes: Option<u64>,
}

/// One process using dedicated GPU memory, as the GPU counters report it.
/// `name` is None when the process could not be opened, so the reader still
/// reports the pid and bytes without guessing a name.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct TopVramProcess {
    pub name: Option<String>,
    pub pid: Option<u32>,
    pub used_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct VramReadout {
    pub reported: bool,
    pub used_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub percent_used: Option<f64>,
    pub gpu_name: Option<String>,
    pub per_engine: Vec<EngineVram>,
    pub top_process: Option<TopVramProcess>,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct PowerReadout {
    pub reported: bool,
    pub watts: Option<f64>,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct RamReadout {
    pub reported: bool,
    pub used_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub percent_used: Option<f64>,
    pub note: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SpeedReadout {
    /// True when the running engine reported at least one speed number.
    pub reported: bool,
    pub engine_id: Option<String>,
    pub engine_name: Option<String>,
    pub tokens_per_second: Option<f64>,
    pub tokens_per_second_note: String,
    pub model_load_ms: Option<f64>,
    pub model_load_note: String,
    pub reply_latency_ms: Option<f64>,
    pub reply_latency_note: String,
}

impl SpeedReadout {
    fn unreported(engine_id: Option<String>, engine_name: Option<String>, note: &str) -> Self {
        Self {
            reported: false,
            engine_id,
            engine_name,
            tokens_per_second: None,
            tokens_per_second_note: note.to_string(),
            model_load_ms: None,
            model_load_note: note.to_string(),
            reply_latency_ms: None,
            reply_latency_note: note.to_string(),
        }
    }

    fn finish(mut self) -> Self {
        self.reported = self.tokens_per_second.is_some()
            || self.model_load_ms.is_some()
            || self.reply_latency_ms.is_some();
        self
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RunningEngine {
    pub id: String,
    pub name: String,
    pub model: Option<String>,
    pub pid: Option<u32>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct MonitorSnapshot {
    pub context: ContextReadout,
    pub vram: VramReadout,
    pub power: PowerReadout,
    pub ram: RamReadout,
    pub speed: SpeedReadout,
    pub loaded_model: Option<String>,
    pub loaded_engine: Option<String>,
    pub running_engines: Vec<RunningEngine>,
    pub warnings: Vec<String>,
    pub thresholds: Thresholds,
}

/// One managed engine as the Monitor sees it. Built by the server from the
/// engine manager and settings.
#[derive(Clone, Debug)]
pub struct MonitoredEngine {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub pid: Option<u32>,
    pub endpoint: Option<String>,
    pub api_key_file: Option<PathBuf>,
    pub log_file: Option<PathBuf>,
}

/// Reads context/model stats from an engine's own API. A real engine that
/// does not report a value returns `reported: false` with a note.
pub trait ContextProbe: Send + Sync {
    fn probe(
        &self,
        engine_id: &str,
        engine_name: &str,
        endpoint: &str,
        api_key_file: Option<&Path>,
    ) -> ContextReadout;
}

/// Reads speed values the running engine already reports. It never estimates:
/// missing values stay `None` with a short note that says why.
pub trait SpeedProbe: Send + Sync {
    fn probe(&self, engine: &MonitoredEngine) -> SpeedReadout;
}

/// Used by MonitorService::new when a test does not supply a speed probe.
/// Production uses HttpSpeedProbe through MonitorService::system().
pub struct NoSpeedProbe;

impl SpeedProbe for NoSpeedProbe {
    fn probe(&self, engine: &MonitoredEngine) -> SpeedReadout {
        SpeedReadout::unreported(
            Some(engine.id.clone()),
            Some(engine.name.clone()),
            "Speed is not reported.",
        )
    }
}

/// Prometheus sample lines from llama-server `/metrics`, keyed by metric name.
pub fn parse_prometheus_metrics(text: &str) -> BTreeMap<String, f64> {
    let mut metrics = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let name = fields.next().unwrap_or_default();
        let Some(value) = fields.next().and_then(|value| value.parse::<f64>().ok()) else {
            continue;
        };
        if !value.is_finite() {
            continue;
        }
        let base = name.split('{').next().unwrap_or(name);
        metrics.insert(base.to_string(), value);
    }
    metrics
}

/// Generation tokens per second from llama.cpp metrics: the gauge when it is
/// positive, otherwise the two token counters. Never returns zero as a speed.
pub fn parse_generation_tps(metrics: &BTreeMap<String, f64>) -> Option<f64> {
    if let Some(gauge) = metrics
        .get("llamacpp:predicted_tokens_seconds")
        .copied()
        .filter(|value| value.is_finite() && *value > 0.0)
    {
        return Some(gauge);
    }
    let tokens = metrics.get("llamacpp:tokens_predicted_total")?;
    let seconds = metrics.get("llamacpp:tokens_predicted_seconds_total")?;
    if *tokens > 0.0 && *seconds > 0.0 {
        Some(tokens / seconds)
    } else {
        None
    }
}

/// The `load time = 1234.56 ms` line that llama.cpp prints after loading a
/// model. `None` when the log has no such line.
pub fn parse_load_time_ms(text: &str) -> Option<f64> {
    let mut found = None;
    for line in text.lines() {
        if !line.contains("load time") {
            continue;
        }
        let Some(before_ms) = line.split(" ms").next() else {
            continue;
        };
        if before_ms == line.trim() {
            continue;
        }
        let Some(number) = before_ms.split_whitespace().last() else {
            continue;
        };
        if let Ok(ms) = number.parse::<f64>() {
            if ms.is_finite() && ms > 0.0 {
                found = Some(ms);
            }
        }
    }
    found
}

/// Real speed probe over loopback HTTP and the managed engine log.
pub struct HttpSpeedProbe {
    agent: ureq::Agent,
}

impl HttpSpeedProbe {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(600))
            .timeout_read(Duration::from_millis(900))
            .timeout_write(Duration::from_millis(400))
            .build();
        Self { agent }
    }

    fn get_text(&self, url: &str, bearer: Option<&str>) -> Result<String, String> {
        let mut request = self.agent.get(url).set("User-Agent", concat!("jarvis-settings/", env!("CARGO_PKG_VERSION")));
        if let Some(token) = bearer {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        let response = request.call().map_err(|error| match error {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            other => format!("{other}"),
        })?;
        response
            .into_string()
            .map_err(|error| format!("could not read metrics: {error}"))
    }
}

impl Default for HttpSpeedProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeedProbe for HttpSpeedProbe {
    fn probe(&self, engine: &MonitoredEngine) -> SpeedReadout {
        let mut readout = SpeedReadout::unreported(
            Some(engine.id.clone()),
            Some(engine.name.clone()),
            "",
        );
        if engine.id != "llama.cpp" {
            let name = &engine.name;
            readout.tokens_per_second_note = format!("{name} does not report tokens per second.");
            readout.model_load_note = format!("{name} does not report model load time.");
            readout.reply_latency_note = format!("{name} does not report reply latency.");
            return readout.finish();
        }
        let endpoint = engine.endpoint.as_deref().unwrap_or("");
        let base = endpoint.strip_suffix("/v1").unwrap_or(endpoint).trim_end_matches('/');
        let token = engine
            .api_key_file
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty());
        match self.get_text(&format!("{base}/metrics"), token.as_deref()) {
            Ok(text) => {
                let metrics = parse_prometheus_metrics(&text);
                match parse_generation_tps(&metrics) {
                    Some(tps) => {
                        readout.tokens_per_second = Some((tps * 10.0).round() / 10.0);
                        readout.tokens_per_second_note =
                            "Generation speed from llama-server /metrics.".to_string();
                    }
                    None => {
                        readout.tokens_per_second_note =
                            "llama-server /metrics has no generation speed yet.".to_string();
                    }
                }
            }
            Err(error) => {
                readout.tokens_per_second_note =
                    format!("llama-server did not answer /metrics ({error}).");
            }
        }
        match engine.log_file.as_deref().map(std::fs::read_to_string) {
            Some(Ok(text)) => match parse_load_time_ms(&text) {
                Some(ms) => {
                    readout.model_load_ms = Some(ms);
                    readout.model_load_note = "Model load time from the llama-server log.".to_string();
                }
                None => {
                    readout.model_load_note =
                        "The llama-server log has no load time line.".to_string();
                }
            },
            Some(Err(error)) => {
                readout.model_load_note = format!("Could not read the engine log: {error}.");
            }
            None => {
                readout.model_load_note = "No engine log file is available.".to_string();
            }
        }
        readout.reply_latency_note =
            "llama-server does not report reply latency.".to_string();
        readout.finish()
    }
}

/// Dedicated GPU memory of one process, in bytes. `None` when unreadable.
pub trait ProcessVram: Send + Sync {
    fn dedicated_bytes(&self, pid: u32) -> Option<u64>;

    /// The process using the most dedicated GPU memory, when the reader can
    /// tell. None when it cannot be measured.
    fn top_process(&self) -> Option<TopVramProcess> {
        None
    }
}

/// The real process reader: the existing `jarvis-core` Windows GPU Process
/// Memory counters (`\GPU Process Memory(*)\Dedicated Usage`). Off Windows it
/// reports nothing, so the Monitor degrades to "not reported".
pub struct DefaultProcessVram;

impl ProcessVram for DefaultProcessVram {
    #[cfg(windows)]
    fn dedicated_bytes(&self, pid: u32) -> Option<u64> {
        jarvis_core::diagnostics::process_gpu_memory(pid)
            .map(|memory| memory.dedicated_bytes)
    }

    #[cfg(not(windows))]
    fn dedicated_bytes(&self, _pid: u32) -> Option<u64> {
        None
    }

    fn top_process(&self) -> Option<TopVramProcess> {
        #[cfg(windows)]
        {
            jarvis_core::diagnostics::top_gpu_process().map(|process| TopVramProcess {
                name: process.name,
                pid: Some(process.pid),
                used_bytes: process.dedicated_bytes,
            })
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

/// Percent of a total, rounded to one decimal. `None` when total is zero.
pub fn percent(used: u64, total: u64) -> Option<f64> {
    if total == 0 {
        return None;
    }
    Some(((used as f64 / total as f64) * 1000.0).round() / 10.0)
}

fn at_or_above(used: u64, total: u64, threshold_percent: u8) -> bool {
    total > 0 && (used as u128) * 100 >= (total as u128) * (threshold_percent as u128)
}

/// The VRAM high-water warning line, if VRAM use is at or above the mark.
pub fn vram_warning(vram: &VramReadout, threshold_percent: u8) -> Option<String> {
    if !vram.reported {
        return None;
    }
    let used = vram.used_bytes?;
    let total = vram.total_bytes?;
    if !at_or_above(used, total, threshold_percent) {
        return None;
    }
    let percent_text = percent(used, total)
        .map(|value| format!("{value:.1}%"))
        .unwrap_or_default();
    Some(format!(
        "VRAM is close to full: {} of {} used ({percent_text}, warning at {threshold_percent}%). Unload the model before playing games.",
        human_bytes(used),
        human_bytes(total)
    ))
}

/// The context high-water warning line, if context use is at or above the mark.
pub fn context_warning(context: &ContextReadout, threshold_percent: u8) -> Option<String> {
    if !context.reported {
        return None;
    }
    let used = context.used_tokens?;
    let total = context.total_tokens?;
    if !at_or_above(used, total, threshold_percent) {
        return None;
    }
    let percent_text = percent(used, total)
        .map(|value| format!("{value:.1}%"))
        .unwrap_or_default();
    Some(format!(
        "Context is close to full: {} of {} tokens used ({percent_text}, warning at {threshold_percent}%). Start a new chat or unload the model to free it.",
        used, total
    ))
}

/// All warning lines for a snapshot: VRAM first, then context.
pub fn warning_lines(vram: &VramReadout, context: &ContextReadout, config: &MonitorConfig) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(line) = vram_warning(vram, config.vram_warn_percent) {
        lines.push(line);
    }
    if let Some(line) = context_warning(context, config.context_warn_percent) {
        lines.push(line);
    }
    lines
}

/// Context numbers parsed from one llama-server `/props` and `/slots` reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlamaContext {
    pub model: Option<String>,
    pub total_tokens: u64,
    pub used_tokens: u64,
}

/// Reads llama-server's own context stats. Used tokens on each slot are
/// `n_prompt_tokens` + `next_token[0].n_decoded` (the tokens kept in the
/// prompt cache plus the tokens decoded for the reply), clamped to the
/// model's context size from `/props`.
pub fn parse_llama_stats(props: &Value, slots: &Value) -> Result<LlamaContext, String> {
    let model = props
        .get("model_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| {
            Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string())
        })
        .or_else(|| {
            props
                .get("model_alias")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|alias| !alias.is_empty())
                .map(str::to_string)
        });
    let slot_list = slots
        .as_array()
        .ok_or_else(|| "llama-server /slots reply is not a list.".to_string())?;
    if slot_list.is_empty() {
        return Err("llama-server reported no model slots.".to_string());
    }
    let props_ctx = props
        .pointer("/default_generation_settings/n_ctx")
        .and_then(Value::as_u64)
        .filter(|value| *value > 0);
    let slot_ctx: u64 = slot_list
        .iter()
        .filter_map(|slot| slot.get("n_ctx").and_then(Value::as_u64))
        .sum();
    let total_tokens = props_ctx
        .or_else(|| (slot_ctx > 0).then_some(slot_ctx))
        .ok_or_else(|| "llama-server did not report its context size.".to_string())?;
    let mut used = 0u64;
    for slot in slot_list {
        let prompt = slot
            .get("n_prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let decoded = slot
            .pointer("/next_token/0/n_decoded")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        used = used.saturating_add(prompt).saturating_add(decoded);
    }
    Ok(LlamaContext {
        model,
        total_tokens,
        used_tokens: used.min(total_tokens),
    })
}

/// Finds a model name and optional context limit in an OpenAI-style model
/// list (Strata `/v1/models`, Magnitude `/inference/v1/models`).
pub fn parse_model_list(value: &Value) -> (Option<String>, Option<u64>) {
    let list = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| value.get("models").and_then(Value::as_array));
    let first = list.and_then(|items| items.first()).unwrap_or(value);
    let model = ["id", "name", "model"]
        .iter()
        .find_map(|key| first.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let context = ["context_length", "max_model_len", "n_ctx"]
        .iter()
        .find_map(|key| first.get(*key).and_then(Value::as_u64))
        .or_else(|| {
            first
                .get("meta")
                .and_then(|meta| {
                    ["n_ctx", "context_length", "max_model_len"]
                        .iter()
                        .find_map(|key| meta.get(*key).and_then(Value::as_u64))
                })
        })
        .filter(|value| *value > 0);
    (model, context)
}

/// Real engine stats over loopback HTTP with short timeouts.
pub struct HttpContextProbe {
    agent: ureq::Agent,
}

impl HttpContextProbe {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(600))
            .timeout_read(Duration::from_millis(900))
            .timeout_write(Duration::from_millis(400))
            .build();
        Self { agent }
    }

    fn get_json(&self, url: &str, bearer: Option<&str>) -> Result<Value, String> {
        let mut request = self.agent.get(url).set("User-Agent", concat!("jarvis-settings/", env!("CARGO_PKG_VERSION")));
        if let Some(token) = bearer {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        let response = request.call().map_err(|error| match error {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            other => format!("{other}"),
        })?;
        if !response
            .header("content-type")
            .is_some_and(|value| value.to_ascii_lowercase().contains("json"))
        {
            // The JSON parser below still decides; llama-server always sets it.
        }
        response
            .into_json::<Value>()
            .map_err(|error| format!("invalid JSON: {error}"))
    }

    fn probe_llama(&self, engine_id: &str, engine_name: &str, endpoint: &str, api_key_file: Option<&Path>) -> ContextReadout {
        let base = endpoint.strip_suffix("/v1").unwrap_or(endpoint).trim_end_matches('/');
        let token = api_key_file
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty());
        let unreported = |note: String| ContextReadout {
            reported: false,
            engine_id: Some(engine_id.to_string()),
            engine_name: Some(engine_name.to_string()),
            model: None,
            total_tokens: None,
            used_tokens: None,
            left_tokens: None,
            percent_used: None,
            note,
        };
        let props = match self.get_json(&format!("{base}/props"), token.as_deref()) {
            Ok(value) => value,
            Err(error) => {
                return unreported(format!(
                    "llama-server did not answer /props at {base} ({error})."
                ))
            }
        };
        let slots = match self.get_json(&format!("{base}/slots"), token.as_deref()) {
            Ok(value) => value,
            Err(error) => {
                return unreported(format!(
                    "llama-server did not answer /slots at {base} ({error})."
                ))
            }
        };
        match parse_llama_stats(&props, &slots) {
            Ok(stats) => {
                let left = stats.total_tokens.saturating_sub(stats.used_tokens);
                ContextReadout {
                    reported: true,
                    engine_id: Some(engine_id.to_string()),
                    engine_name: Some(engine_name.to_string()),
                    model: stats.model,
                    total_tokens: Some(stats.total_tokens),
                    used_tokens: Some(stats.used_tokens),
                    left_tokens: Some(left),
                    percent_used: percent(stats.used_tokens, stats.total_tokens),
                    note: "Read from llama-server /props and /slots.".to_string(),
                }
            }
            Err(error) => unreported(error),
        }
    }

    fn probe_strata(&self, engine_id: &str, engine_name: &str, endpoint: &str) -> ContextReadout {
        let base = endpoint.strip_suffix("/v1").unwrap_or(endpoint).trim_end_matches('/');
        let token = std::env::var("STRATA_API_KEY").ok().filter(|key| !key.trim().is_empty());
        let mut readout = ContextReadout {
            reported: false,
            engine_id: Some(engine_id.to_string()),
            engine_name: Some(engine_name.to_string()),
            model: None,
            total_tokens: None,
            used_tokens: None,
            left_tokens: None,
            percent_used: None,
            note: "Strata does not report current context use.".to_string(),
        };
        match self.get_json(&format!("{base}/v1/models"), token.as_deref()) {
            Ok(value) => {
                let (model, context_limit) = parse_model_list(&value);
                readout.model = model;
                readout.total_tokens = context_limit;
                readout.note = match (&readout.model, context_limit) {
                    (Some(name), Some(limit)) => format!(
                        "Strata reports the model {name} and a {limit}-token context limit, but not current context use."
                    ),
                    (Some(name), None) => format!(
                        "Strata reports the model {name}, but not its context use."
                    ),
                    (None, Some(limit)) => format!(
                        "Strata reports a {limit}-token context limit, but not current context use."
                    ),
                    (None, None) => "Strata does not report current context use.".to_string(),
                };
            }
            Err(error) => {
                readout.note = format!(
                    "Strata did not answer its model list at {base}/v1/models ({error}); it does not report context use."
                );
            }
        }
        readout
    }

    fn probe_magnitude(&self, engine_id: &str, engine_name: &str, endpoint: &str) -> ContextReadout {
        let base = endpoint.trim_end_matches('/');
        let mut readout = ContextReadout {
            reported: false,
            engine_id: Some(engine_id.to_string()),
            engine_name: Some(engine_name.to_string()),
            model: None,
            total_tokens: None,
            used_tokens: None,
            left_tokens: None,
            percent_used: None,
            note: "Magnitude does not report context use.".to_string(),
        };
        match self.get_json(&format!("{base}/models"), None) {
            Ok(value) => {
                let (model, _) = parse_model_list(&value);
                if let Some(name) = &model {
                    readout.note = format!(
                        "Magnitude reports the model {name}, but not context use."
                    );
                }
                readout.model = model;
            }
            Err(error) => {
                readout.note = format!(
                    "Magnitude did not answer its model list at {base}/models ({error}); it does not report context use."
                );
            }
        }
        readout
    }
}

impl Default for HttpContextProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl ContextProbe for HttpContextProbe {
    fn probe(
        &self,
        engine_id: &str,
        engine_name: &str,
        endpoint: &str,
        api_key_file: Option<&Path>,
    ) -> ContextReadout {
        match engine_id {
            "llama.cpp" => self.probe_llama(engine_id, engine_name, endpoint, api_key_file),
            "strata" => self.probe_strata(engine_id, engine_name, endpoint),
            "magnitude" => self.probe_magnitude(engine_id, engine_name, endpoint),
            other => ContextReadout {
                reported: false,
                engine_id: Some(other.to_string()),
                engine_name: Some(engine_name.to_string()),
                model: None,
                total_tokens: None,
                used_tokens: None,
                left_tokens: None,
                percent_used: None,
                note: format!("{engine_name} does not report context use."),
            },
        }
    }
}

pub struct MonitorService {
    hardware: Arc<dyn HardwareSource>,
    probe: Arc<dyn ContextProbe>,
    process_vram: Arc<dyn ProcessVram>,
    speed_probe: Arc<dyn SpeedProbe>,
}

impl MonitorService {
    pub fn new(
        hardware: Arc<dyn HardwareSource>,
        probe: Arc<dyn ContextProbe>,
        process_vram: Arc<dyn ProcessVram>,
    ) -> Self {
        Self {
            hardware,
            probe,
            process_vram,
            speed_probe: Arc::new(NoSpeedProbe),
        }
    }

    /// Adds the real speed probe. Tests can pass a fake through this too.
    pub fn with_speed_probe(mut self, speed_probe: Arc<dyn SpeedProbe>) -> Self {
        self.speed_probe = speed_probe;
        self
    }

    pub fn system() -> Self {
        Self::new(
            Arc::new(SystemHardware::new()),
            Arc::new(HttpContextProbe::new()),
            Arc::new(DefaultProcessVram),
        )
        .with_speed_probe(Arc::new(HttpSpeedProbe::new()))
    }

    /// Total dedicated VRAM from the real hardware sensor, when it reports it.
    pub fn vram_total_bytes(&self) -> Option<u64> {
        self.hardware.read().vram_total_bytes.filter(|bytes| *bytes > 0)
    }

    pub fn snapshot(&self, engines: &[MonitoredEngine], config: &MonitorConfig) -> MonitorSnapshot {
        let hardware: HardwareReadout = self.hardware.read();
        let running: Vec<&MonitoredEngine> = engines.iter().filter(|engine| engine.running).collect();

        let probed: Vec<(&MonitoredEngine, ContextReadout)> = running
            .iter()
            .map(|engine| {
                let readout = self.probe.probe(
                    &engine.id,
                    &engine.name,
                    engine.endpoint.as_deref().unwrap_or(""),
                    engine.api_key_file.as_deref(),
                );
                (*engine, readout)
            })
            .collect();

        let context = probed
            .iter()
            .find(|(_, readout)| readout.reported)
            .or_else(|| probed.first())
            .map(|(_, readout)| readout.clone())
            .unwrap_or_else(|| ContextReadout {
                reported: false,
                engine_id: None,
                engine_name: None,
                model: None,
                total_tokens: None,
                used_tokens: None,
                left_tokens: None,
                percent_used: None,
                note: "No Jarvis engine is running, so context use is not reported.".to_string(),
            });
        let loaded_model = context.model.clone().or_else(|| {
            probed
                .iter()
                .find_map(|(_, readout)| readout.model.clone())
        });
        let loaded_engine = probed
            .iter()
            .find(|(_, readout)| readout.model.is_some())
            .map(|(engine, _)| engine.name.clone());

        let running_engines: Vec<RunningEngine> = probed
            .iter()
            .map(|(engine, readout)| RunningEngine {
                id: engine.id.clone(),
                name: engine.name.clone(),
                model: readout.model.clone(),
                pid: engine.pid,
            })
            .collect();

        // VRAM: used is the sum of running Jarvis engine processes' dedicated
        // graphics memory on Windows; total is the adapter total from the
        // shared sensor. On Linux the graphics driver reports system-wide
        // used and total, which win when both are present.
        let mut per_engine = Vec::new();
        let mut used_sum = 0u64;
        let mut measured = 0usize;
        let mut unmeasured = 0usize;
        for engine in &running {
            let used = engine
                .pid
                .and_then(|pid| self.process_vram.dedicated_bytes(pid));
            if engine.pid.is_some() {
                match used {
                    Some(bytes) => {
                        used_sum = used_sum.saturating_add(bytes);
                        measured += 1;
                    }
                    None => unmeasured += 1,
                }
            }
            per_engine.push(EngineVram {
                id: engine.id.clone(),
                name: engine.name.clone(),
                pid: engine.pid,
                used_bytes: used,
            });
        }
        let system_vram = hardware
            .vram_used_bytes
            .zip(hardware.vram_total_bytes)
            .filter(|(_, total)| *total > 0);
        let top_process = self.process_vram.top_process();
        let vram = if let Some((used, total)) = system_vram {
            VramReadout {
                reported: true,
                used_bytes: Some(used),
                total_bytes: Some(total),
                percent_used: percent(used, total),
                gpu_name: hardware.gpu_name.clone(),
                per_engine,
                top_process: top_process.clone(),
                note: hardware.vram_note.clone().unwrap_or_else(|| {
                    "Used and total are reported by the graphics driver.".to_string()
                }),
            }
        } else {
            match hardware.vram_total_bytes {
            Some(total) if total > 0 && (measured > 0 || unmeasured == 0) => {
                let mut note = if running.is_empty() {
                    "No Jarvis engine is running; used shows only Jarvis engine graphics memory."
                        .to_string()
                } else {
                    "Used is the dedicated graphics memory of the running Jarvis engines (GPU Process Memory counters); total is the adapter's dedicated memory."
                        .to_string()
                };
                if unmeasured > 0 {
                    note.push_str(&format!(
                        " {unmeasured} running engine process did not report graphics memory."
                    ));
                }
                VramReadout {
                    reported: true,
                    used_bytes: Some(used_sum),
                    total_bytes: Some(total),
                    percent_used: percent(used_sum, total),
                    gpu_name: hardware.gpu_name.clone(),
                    per_engine,
                    top_process: top_process.clone(),
                    note,
                }
            }
            Some(total) if total > 0 => VramReadout {
                reported: false,
                used_bytes: None,
                total_bytes: Some(total),
                percent_used: None,
                gpu_name: hardware.gpu_name.clone(),
                per_engine,
                top_process: top_process.clone(),
                note: "GPU memory used is not reported: the running engine process could not be read from the GPU Process Memory counters.".to_string(),
            },
            _ => VramReadout {
                reported: false,
                used_bytes: None,
                total_bytes: None,
                percent_used: None,
                gpu_name: hardware.gpu_name.clone(),
                per_engine,
                top_process,
                note: hardware
                    .vram_note
                    .clone()
                    .unwrap_or_else(|| "GPU memory is not reported on this system.".to_string()),
            },
            }
        };

        let (reported, watts, power_note) = match hardware.power_watts {
            Some(watts) if watts.is_finite() && watts > 0.0 => (
                true,
                Some((watts * 10.0).round() / 10.0),
                hardware
                    .power_note
                    .clone()
                    .unwrap_or_else(|| "Reported by the hardware.".to_string()),
            ),
            _ => (
                false,
                None,
                hardware
                    .power_note
                    .clone()
                    .unwrap_or_else(|| "Power is not reported by this PC.".to_string()),
            ),
        };
        let power = PowerReadout {
            reported,
            watts,
            note: power_note,
        };

        let ram = match (hardware.ram_used_bytes, hardware.ram_total_bytes) {
            (Some(used), Some(total)) if total > 0 => RamReadout {
                reported: true,
                used_bytes: Some(used),
                total_bytes: Some(total),
                percent_used: percent(used, total),
                note: "Physical memory in use.".to_string(),
            },
            _ => RamReadout {
                reported: false,
                used_bytes: None,
                total_bytes: hardware.ram_total_bytes,
                percent_used: None,
                note: hardware
                    .ram_note
                    .clone()
                    .unwrap_or_else(|| "RAM is not reported on this system.".to_string()),
            },
        };

        let speed = match running.first() {
            Some(engine) => self.speed_probe.probe(engine),
            None => SpeedReadout::unreported(
                None,
                None,
                "No Jarvis engine is running, so speed is not reported.",
            ),
        };

        let warnings = warning_lines(&vram, &context, config);
        MonitorSnapshot {
            context,
            vram,
            power,
            ram,
            speed,
            loaded_model,
            loaded_engine,
            running_engines,
            warnings,
            thresholds: Thresholds::from(config),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    struct FakeHardware(HardwareReadout);
    impl HardwareSource for FakeHardware {
        fn read(&self) -> HardwareReadout {
            self.0.clone()
        }
    }

    struct FakeProbe {
        replies: HashMap<String, ContextReadout>,
        calls: Mutex<Vec<String>>,
        panics_if_called: bool,
    }

    impl FakeProbe {
        fn new(replies: Vec<(&str, ContextReadout)>) -> Self {
            Self {
                replies: replies
                    .into_iter()
                    .map(|(id, reply)| (id.to_string(), reply))
                    .collect(),
                calls: Mutex::new(Vec::new()),
                panics_if_called: false,
            }
        }
    }

    impl ContextProbe for FakeProbe {
        fn probe(
            &self,
            engine_id: &str,
            engine_name: &str,
            _endpoint: &str,
            _api_key_file: Option<&Path>,
        ) -> ContextReadout {
            if self.panics_if_called {
                panic!("probe should not be called for a stopped engine");
            }
            self.calls.lock().unwrap().push(engine_id.to_string());
            self.replies.get(engine_id).cloned().unwrap_or_else(|| ContextReadout {
                reported: false,
                engine_id: Some(engine_id.to_string()),
                engine_name: Some(engine_name.to_string()),
                note: "fake probe has no reply".to_string(),
                ..Default::default()
            })
        }
    }

    struct FakeVram(HashMap<u32, Option<u64>>);
    impl ProcessVram for FakeVram {
        fn dedicated_bytes(&self, pid: u32) -> Option<u64> {
            self.0.get(&pid).copied().flatten()
        }
    }

    fn engine(id: &str, name: &str, running: bool, pid: Option<u32>) -> MonitoredEngine {
        MonitoredEngine {
            id: id.to_string(),
            name: name.to_string(),
            running,
            pid,
            endpoint: Some("http://127.0.0.1:1/v1".to_string()),
            api_key_file: None,
            log_file: None,
        }
    }

    fn llama_context(total: u64, used: u64, model: &str) -> ContextReadout {
        ContextReadout {
            reported: true,
            engine_id: Some("llama.cpp".to_string()),
            engine_name: Some("llama.cpp".to_string()),
            model: Some(model.to_string()),
            total_tokens: Some(total),
            used_tokens: Some(used),
            left_tokens: Some(total.saturating_sub(used)),
            percent_used: percent(used, total),
            note: "fake llama stats".to_string(),
        }
    }

    #[test]
    fn warning_thresholds_fire_at_or_above_the_high_water_mark() {
        let mut context = llama_context(8192, 6963, "m.gguf");
        let config = MonitorConfig::default();
        assert_eq!(config.vram_warn_percent, 90);
        assert_eq!(config.context_warn_percent, 85);
        // 6963 / 8192 = 84.99%, just below 85%.
        assert_eq!(context_warning(&context, 85), None);
        context.used_tokens = Some(6964);
        assert!(context_warning(&context, 85).is_some());
        context.used_tokens = Some(8192);
        let line = context_warning(&context, 85).unwrap();
        assert!(line.contains("8192 of 8192 tokens"), "{line}");
        assert!(line.contains("warning at 85%"), "{line}");
        assert!(line.contains("100.0%"), "{line}");

        let mut vram = VramReadout {
            reported: true,
            used_bytes: Some(899),
            total_bytes: Some(1000),
            ..Default::default()
        };
        assert_eq!(vram_warning(&vram, 90), None);
        vram.used_bytes = Some(900);
        let line = vram_warning(&vram, 90).unwrap();
        assert!(line.contains("warning at 90%"), "{line}");
        assert!(line.contains("Unload the model before playing games"), "{line}");
        vram.used_bytes = Some(1000);
        vram.total_bytes = Some(1000);
        assert!(vram_warning(&vram, 100).is_some());
        // Unreported values never warn, even at threshold 1.
        vram.reported = false;
        assert_eq!(vram_warning(&vram, 1), None);
        let empty = ContextReadout::default();
        assert_eq!(context_warning(&empty, 1), None);
        let zero = VramReadout {
            reported: true,
            used_bytes: Some(0),
            total_bytes: Some(0),
            ..Default::default()
        };
        assert_eq!(vram_warning(&zero, 1), None);
    }

    #[test]
    fn warning_lines_use_both_marks_and_custom_thresholds() {
        let vram = VramReadout {
            reported: true,
            used_bytes: Some(850),
            total_bytes: Some(1000),
            ..Default::default()
        };
        let context = llama_context(1000, 860, "m.gguf");
        let defaults = MonitorConfig::default();
        let lines = warning_lines(&vram, &context, &defaults);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("Context is close to full"), "{lines:?}");
        let strict = MonitorConfig {
            vram_warn_percent: 80,
            context_warn_percent: 70,
        };
        let lines = warning_lines(&vram, &context, &strict);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("VRAM is close to full"), "{lines:?}");
        assert!(lines[1].starts_with("Context is close to full"), "{lines:?}");
    }

    #[test]
    fn llama_stats_maths_uses_prompt_and_decoded_tokens_clamped_to_context() {
        let props = serde_json::json!({
            "model_path": "/home/u/.jarvis/models/LFM3-1.7B-Q4_K_M.gguf",
            "default_generation_settings": { "n_ctx": 8192 },
            "total_slots": 1
        });
        let slots = serde_json::json!([{
            "id": 0,
            "n_ctx": 8192,
            "is_processing": false,
            "n_prompt_tokens": 6000,
            "next_token": [{ "has_next_token": true, "n_remain": 100, "n_decoded": 1024 }]
        }]);
        let stats = parse_llama_stats(&props, &slots).unwrap();
        assert_eq!(stats.model.as_deref(), Some("LFM3-1.7B-Q4_K_M.gguf"));
        assert_eq!(stats.total_tokens, 8192);
        assert_eq!(stats.used_tokens, 7024);
        assert_eq!(percent(stats.used_tokens, stats.total_tokens), Some(85.7));

        // Tokens above the context size are clamped.
        let busy = serde_json::json!([{
            "n_ctx": 8192,
            "n_prompt_tokens": 9000,
            "next_token": [{ "n_decoded": 500 }]
        }]);
        let stats = parse_llama_stats(&props, &busy).unwrap();
        assert_eq!(stats.used_tokens, 8192);

        // An idle slot reports zero used.
        let idle = serde_json::json!([{ "n_ctx": 8192, "n_prompt_tokens": 0 }]);
        assert_eq!(parse_llama_stats(&props, &idle).unwrap().used_tokens, 0);

        // Falling back to the slot's n_ctx when /props has none.
        let no_props_ctx = serde_json::json!({ "model_path": "/models/a.gguf" });
        let stats = parse_llama_stats(&no_props_ctx, &idle).unwrap();
        assert_eq!(stats.total_tokens, 8192);

        // Missing context size and empty slots degrade with a reason.
        assert!(parse_llama_stats(&serde_json::json!({}), &serde_json::json!([])).is_err());
        assert!(parse_llama_stats(&props, &serde_json::json!([])).is_err());
        assert!(parse_llama_stats(&props, &serde_json::json!({})).is_err());
    }

    #[test]
    fn model_list_parsers_read_strata_and_magnitude_shapes() {
        let strata = serde_json::json!({
            "object": "list",
            "data": [{
                "id": "strata-qwen3-8b",
                "object": "model",
                "context_length": 32768,
                "meta": { "n_ctx": 32768 }
            }]
        });
        assert_eq!(
            parse_model_list(&strata),
            (Some("strata-qwen3-8b".to_string()), Some(32768))
        );
        let nested = serde_json::json!({ "data": [{ "id": "m", "meta": { "n_ctx": 16384 } }] });
        assert_eq!(parse_model_list(&nested), (Some("m".to_string()), Some(16384)));
        let magnitude = serde_json::json!({ "models": [{ "name": "magnitude-coder" }] });
        assert_eq!(parse_model_list(&magnitude), (Some("magnitude-coder".to_string()), None));
        let empty = serde_json::json!({ "data": [] });
        assert_eq!(parse_model_list(&empty), (None, None));
    }

    #[test]
    fn snapshot_with_fake_sources_computes_all_readouts_and_warnings() {
        let gb = 1024 * 1024 * 1024u64;
        let hardware = FakeHardware(HardwareReadout {
            ram_used_bytes: Some(6 * gb),
            ram_total_bytes: Some(16 * gb),
            ram_note: None,
            gpu_name: Some("Fake GPU".to_string()),
            vram_used_bytes: None,
            vram_total_bytes: Some(10 * gb),
            vram_note: None,
            power_watts: Some(42.46),
            power_note: Some("fake power sensor".to_string()),
        });
        let probe = FakeProbe::new(vec![(
            "llama.cpp",
            llama_context(8192, 7000, "LFM3-1.7B-Q4_K_M.gguf"),
        )]);
        let mut vram_readings = HashMap::new();
        vram_readings.insert(111, Some(9_500_000_000));
        let service = MonitorService::new(
            Arc::new(hardware),
            Arc::new(probe),
            Arc::new(FakeVram(vram_readings)),
        );
        let engines = vec![
            engine("llama.cpp", "llama.cpp", true, Some(111)),
            engine("strata", "Strata", false, None),
            engine("magnitude", "Magnitude", false, None),
        ];
        let snapshot = service.snapshot(&engines, &MonitorConfig::default());
        assert_eq!(snapshot.context.used_tokens, Some(7000));
        assert_eq!(snapshot.context.left_tokens, Some(1192));
        assert_eq!(snapshot.context.percent_used, Some(85.4));
        assert_eq!(snapshot.vram.reported, true);
        assert_eq!(snapshot.vram.total_bytes, Some(10 * gb));
        assert_eq!(snapshot.vram.used_bytes, Some(9_500_000_000));
        assert_eq!(snapshot.vram.percent_used, Some(88.5));
        assert_eq!(snapshot.vram.gpu_name.as_deref(), Some("Fake GPU"));
        assert_eq!(snapshot.vram.per_engine.len(), 1);
        assert_eq!(snapshot.power.watts, Some(42.5));
        assert_eq!(snapshot.power.reported, true);
        assert_eq!(snapshot.ram.reported, true);
        assert_eq!(snapshot.ram.percent_used, Some(37.5));
        assert_eq!(snapshot.loaded_model.as_deref(), Some("LFM3-1.7B-Q4_K_M.gguf"));
        assert_eq!(snapshot.loaded_engine.as_deref(), Some("llama.cpp"));
        assert_eq!(snapshot.running_engines.len(), 1);
        // Context is over 85%, VRAM is only 88.5% (under 90%).
        assert_eq!(snapshot.warnings.len(), 1, "{:?}", snapshot.warnings);
        assert!(snapshot.warnings[0].contains("Context is close to full"));
        assert_eq!(snapshot.thresholds.context_warn_percent, 85);

        // Raise VRAM usage to 9.2 GB of 10 GB: both warnings fire.
        let mut vram_readings = HashMap::new();
        vram_readings.insert(111, Some(9_800_000_000));
        let service = MonitorService::new(
            Arc::new(FakeHardware(HardwareReadout {
                ram_used_bytes: Some(6 * gb),
                ram_total_bytes: Some(16 * gb),
                ram_note: None,
                gpu_name: Some("Fake GPU".to_string()),
                vram_used_bytes: None,
                vram_total_bytes: Some(10 * gb),
                vram_note: None,
                power_watts: Some(42.46),
                power_note: Some("fake power sensor".to_string()),
            })),
            Arc::new(FakeProbe::new(vec![(
                "llama.cpp",
                llama_context(8192, 7000, "LFM3-1.7B-Q4_K_M.gguf"),
            )])),
            Arc::new(FakeVram(vram_readings)),
        );
        let snapshot = service.snapshot(&engines, &MonitorConfig::default());
        assert_eq!(snapshot.warnings.len(), 2, "{:?}", snapshot.warnings);
        assert!(snapshot.warnings[0].contains("VRAM is close to full"));
        assert!(snapshot.warnings[1].contains("Context is close to full"));
    }

    #[test]
    fn hardware_reported_vram_is_used_system_wide_without_running_engines() {
        let gb = 1024 * 1024 * 1024u64;
        let hardware = FakeHardware(HardwareReadout {
            ram_used_bytes: Some(4 * gb),
            ram_total_bytes: Some(16 * gb),
            ram_note: None,
            gpu_name: Some("AMD Radeon".to_string()),
            vram_used_bytes: Some(9 * gb),
            vram_total_bytes: Some(10 * gb),
            vram_note: Some("Used and total are reported by the kernel graphics driver (amdgpu).".to_string()),
            power_watts: Some(40.0),
            power_note: Some("Reported by the hwmon power sensor.".to_string()),
        });
        let service = MonitorService::new(
            Arc::new(hardware),
            Arc::new(FakeProbe::new(Vec::new())),
            Arc::new(FakeVram(HashMap::new())),
        );
        let snapshot = service.snapshot(&[], &MonitorConfig::default());
        assert!(snapshot.vram.reported);
        assert_eq!(snapshot.vram.used_bytes, Some(9 * gb));
        assert_eq!(snapshot.vram.total_bytes, Some(10 * gb));
        assert_eq!(snapshot.vram.percent_used, Some(90.0));
        assert_eq!(snapshot.vram.gpu_name.as_deref(), Some("AMD Radeon"));
        assert!(snapshot.vram.note.contains("amdgpu"));
        assert!(snapshot.vram.per_engine.is_empty());
        assert_eq!(snapshot.warnings.len(), 1, "{:?}", snapshot.warnings);
        assert!(snapshot.warnings[0].contains("VRAM is close to full"));
    }

    #[test]
    fn snapshot_without_reports_degrades_gracefully_and_never_invents_values() {
        let hardware = FakeHardware(HardwareReadout {
            power_note: Some("Power is not reported by this PC.".to_string()),
            vram_note: Some("GPU memory is not reported on this system.".to_string()),
            ram_note: Some("RAM is not reported.".to_string()),
            ..Default::default()
        });
        let probe = FakeProbe::new(vec![(
            "strata",
            ContextReadout {
                reported: false,
                engine_id: Some("strata".to_string()),
                engine_name: Some("Strata".to_string()),
                model: Some("strata-qwen3-8b".to_string()),
                total_tokens: Some(32768),
                used_tokens: None,
                left_tokens: None,
                percent_used: None,
                note: "Strata reports the model and limit, but not current context use.".to_string(),
            },
        )]);
        let service = MonitorService::new(
            Arc::new(hardware),
            Arc::new(probe),
            Arc::new(FakeVram(HashMap::new())),
        );
        let engines = vec![engine("strata", "Strata", true, Some(222))];
        let snapshot = service.snapshot(&engines, &MonitorConfig::default());
        assert_eq!(snapshot.context.reported, false);
        assert_eq!(snapshot.context.used_tokens, None);
        assert_eq!(snapshot.context.left_tokens, None);
        assert_eq!(snapshot.context.percent_used, None);
        assert!(snapshot.context.note.contains("not current context use"));
        assert_eq!(snapshot.vram.reported, false);
        assert_eq!(snapshot.vram.used_bytes, None);
        assert_eq!(snapshot.vram.total_bytes, None);
        assert!(snapshot.vram.note.contains("not reported"));
        assert_eq!(snapshot.power.reported, false);
        assert_eq!(snapshot.power.watts, None);
        assert!(snapshot.power.note.contains("not reported"));
        assert_eq!(snapshot.ram.reported, false);
        assert_eq!(snapshot.ram.used_bytes, None);
        assert!(snapshot.warnings.is_empty());
        // The model Strata named is still shown, even without context use.
        assert_eq!(snapshot.loaded_model.as_deref(), Some("strata-qwen3-8b"));
        assert_eq!(snapshot.loaded_engine.as_deref(), Some("Strata"));
    }

    #[test]
    fn snapshot_with_no_engine_running_does_not_probe_and_shows_zero_engine_vram() {
        let service = MonitorService::new(
            Arc::new(FakeHardware(HardwareReadout {
                ram_used_bytes: Some(4 * 1024 * 1024 * 1024),
                ram_total_bytes: Some(8 * 1024 * 1024 * 1024),
                vram_total_bytes: Some(8 * 1024 * 1024 * 1024),
                ..Default::default()
            })),
            Arc::new(FakeProbe {
                replies: HashMap::new(),
                calls: Mutex::new(Vec::new()),
                panics_if_called: true,
            }),
            Arc::new(FakeVram(HashMap::new())),
        );
        let engines = vec![
            engine("llama.cpp", "llama.cpp", false, None),
            engine("strata", "Strata", false, None),
        ];
        let snapshot = service.snapshot(&engines, &MonitorConfig::default());
        assert_eq!(snapshot.context.reported, false);
        assert!(snapshot.context.note.contains("No Jarvis engine is running"));
        assert_eq!(snapshot.loaded_model, None);
        assert_eq!(snapshot.loaded_engine, None);
        assert!(snapshot.running_engines.is_empty());
        assert_eq!(snapshot.vram.reported, true);
        assert_eq!(snapshot.vram.used_bytes, Some(0));
        assert_eq!(snapshot.vram.percent_used, Some(0.0));
        assert!(snapshot.vram.note.contains("No Jarvis engine is running"));
        assert_eq!(snapshot.power.reported, false);
        assert_eq!(snapshot.ram.reported, true);
        assert_eq!(snapshot.ram.percent_used, Some(50.0));
        assert_eq!(snapshot.speed.reported, false);
        assert!(snapshot.speed.tokens_per_second_note.contains("No Jarvis engine"));
        assert!(snapshot.warnings.is_empty());
    }

    #[test]
    fn speed_reads_real_llama_metrics_and_log_load_time_and_marks_latency_not_reported() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = dir.path().join("llama-api-key.txt");
        std::fs::write(&key_file, "secret-test-key\n").unwrap();
        let log_file = dir.path().join("engine.log");
        std::fs::write(
            &log_file,
            "[stderr] llama_perf_context_print:        load time =    2345.67 ms\n[stderr] llama_perf_context_print:       eval time = 100.00 ms\n",
        )
        .unwrap();
        let body = "# HELP llamacpp:predicted_tokens_seconds generation speed\nllamacpp:predicted_tokens_seconds 42.53\nllamacpp:tokens_predicted_total 100\nllamacpp:tokens_predicted_seconds_total 4\n".to_string();
        let base = serve_json(vec![("/metrics", 200, body, Some("secret-test-key".to_string()))]);
        let mut llama = engine("llama.cpp", "llama.cpp", true, Some(77));
        llama.endpoint = Some(format!("{base}/v1"));
        llama.api_key_file = Some(key_file);
        llama.log_file = Some(log_file);
        let readout = HttpSpeedProbe::new().probe(&llama);
        assert_eq!(readout.tokens_per_second, Some(42.5));
        assert_eq!(readout.model_load_ms, Some(2345.67));
        assert_eq!(readout.reply_latency_ms, None);
        assert!(readout.reply_latency_note.contains("does not report reply latency"));
        assert!(readout.reported);

        // The two counters are the fallback when the gauge is missing or zero.
        let mut metrics = parse_prometheus_metrics(
            "llamacpp:predicted_tokens_seconds 0\nllamacpp:tokens_predicted_total 90\nllamacpp:tokens_predicted_seconds_total 3\n",
        );
        assert_eq!(parse_generation_tps(&metrics), Some(30.0));
        metrics.clear();
        assert_eq!(parse_generation_tps(&metrics), None);
        assert_eq!(parse_load_time_ms("no timing here\n"), None);

        // Non-llama engines report nothing instead of guessing.
        let other = engine("strata", "Strata", true, Some(88));
        let readout = HttpSpeedProbe::new().probe(&other);
        assert!(!readout.reported);
        assert!(readout.tokens_per_second.is_none());
        assert!(readout.tokens_per_second_note.contains("Strata does not report"));
    }

    #[test]
    fn snapshot_marks_vram_unreported_when_the_engine_process_cannot_be_read() {
        let gb = 1024 * 1024 * 1024u64;
        let mut vram_readings = HashMap::new();
        vram_readings.insert(333, None);
        let service = MonitorService::new(
            Arc::new(FakeHardware(HardwareReadout {
                vram_total_bytes: Some(8 * gb),
                gpu_name: Some("Fake GPU".to_string()),
                ..Default::default()
            })),
            Arc::new(FakeProbe::new(vec![(
                "llama.cpp",
                llama_context(4096, 100, "m.gguf"),
            )])),
            Arc::new(FakeVram(vram_readings)),
        );
        let snapshot = service.snapshot(
            &[engine("llama.cpp", "llama.cpp", true, Some(333))],
            &MonitorConfig::default(),
        );
        assert_eq!(snapshot.vram.reported, false);
        assert_eq!(snapshot.vram.used_bytes, None);
        assert_eq!(snapshot.vram.total_bytes, Some(8 * gb));
        assert!(snapshot.vram.note.contains("GPU Process Memory counters"));
        assert_eq!(snapshot.vram.per_engine[0].used_bytes, None);
        assert!(snapshot.warnings.is_empty());
    }

    fn serve_json(responses: Vec<(&'static str, u16, String, Option<String>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for (expected_path, code, body, expected_auth) in responses {
                let Ok((mut stream, _)) = listener.accept() else { break };
                let mut buffer = vec![0u8; 8192];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).to_string();
                let first_line = request.lines().next().unwrap_or("");
                assert!(first_line.contains(expected_path), "request was {first_line}");
                if let Some(expected) = expected_auth {
                    let lower = request.to_ascii_lowercase();
                    assert!(
                        lower.contains(&format!("authorization: bearer {}", expected).to_ascii_lowercase()),
                        "request had no bearer token: {request}"
                    );
                }
                let reason = if code == 200 { "OK" } else { "Service Unavailable" };
                let head = format!(
                    "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body.as_bytes());
                let _ = stream.flush();
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn http_probe_reads_real_llama_stats_shape_with_bearer_key() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = dir.path().join("llama-api-key.txt");
        std::fs::write(&key_file, "secret-test-key\n").unwrap();
        let props = serde_json::json!({
            "model_path": "/models/Qwen3-1.7B-Q4_K_M.gguf",
            "default_generation_settings": { "n_ctx": 8192 },
            "total_slots": 1
        })
        .to_string();
        let slots = serde_json::json!([{
            "id": 0,
            "n_ctx": 8192,
            "n_prompt_tokens": 4000,
            "next_token": [{ "has_next_token": false, "n_decoded": 500 }]
        }])
        .to_string();
        let base = serve_json(vec![
            ("/props", 200, props, Some("secret-test-key".to_string())),
            ("/slots", 200, slots, Some("secret-test-key".to_string())),
        ]);
        let probe = HttpContextProbe::new();
        let readout = probe.probe(
            "llama.cpp",
            "llama.cpp",
            &format!("{base}/v1"),
            Some(&key_file),
        );
        assert!(readout.reported, "{}", readout.note);
        assert_eq!(readout.model.as_deref(), Some("Qwen3-1.7B-Q4_K_M.gguf"));
        assert_eq!(readout.total_tokens, Some(8192));
        assert_eq!(readout.used_tokens, Some(4500));
        assert_eq!(readout.left_tokens, Some(3692));
        assert_eq!(readout.percent_used, Some(54.9));
    }

    #[test]
    fn http_probe_degrades_when_an_engine_does_not_answer_or_report() {
        let base = serve_json(vec![(
            "/props",
            503,
            "{\"error\":\"loading\"}".to_string(),
            None,
        )]);
        let probe = HttpContextProbe::new();
        let readout = probe.probe("llama.cpp", "llama.cpp", &format!("{base}/v1"), None);
        assert!(!readout.reported);
        assert_eq!(readout.used_tokens, None);
        assert!(readout.note.contains("did not answer /props"), "{}", readout.note);
        assert!(readout.note.contains("503"), "{}", readout.note);

        let base = serve_json(vec![(
            "/v1/models",
            200,
            serde_json::json!({
                "data": [{ "id": "strata-qwen3-8b", "context_length": 32768 }]
            })
            .to_string(),
            None,
        )]);
        let readout = HttpContextProbe::new().probe("strata", "Strata", &format!("{base}/v1"), None);
        assert!(!readout.reported);
        assert_eq!(readout.model.as_deref(), Some("strata-qwen3-8b"));
        assert_eq!(readout.total_tokens, Some(32768));
        assert_eq!(readout.used_tokens, None);
        assert!(readout.note.contains("not current context use"), "{}", readout.note);

        let base = serve_json(vec![(
            "/inference/v1/models",
            200,
            serde_json::json!({ "models": [{ "name": "magnitude-coder" }] }).to_string(),
            None,
        )]);
        let readout = HttpContextProbe::new().probe(
            "magnitude",
            "Magnitude",
            &format!("{base}/inference/v1"),
            None,
        );
        assert!(!readout.reported);
        assert_eq!(readout.model.as_deref(), Some("magnitude-coder"));
        assert!(readout.note.contains("not context use"), "{}", readout.note);
    }
    struct FakeTopVram;
    impl ProcessVram for FakeTopVram {
        fn dedicated_bytes(&self, _pid: u32) -> Option<u64> {
            None
        }
        fn top_process(&self) -> Option<TopVramProcess> {
            Some(TopVramProcess {
                name: Some("chrome.exe".to_string()),
                pid: Some(4242),
                used_bytes: 3_000_000_000,
            })
        }
    }

    #[test]
    fn snapshot_reports_the_top_vram_process_when_the_reader_can_tell() {
        let hardware = FakeHardware(HardwareReadout {
            gpu_name: Some("Fake GPU".to_string()),
            vram_total_bytes: Some(8_000_000_000),
            ..Default::default()
        });
        let service = MonitorService::new(
            Arc::new(hardware),
            Arc::new(FakeProbe::new(Vec::new())),
            Arc::new(FakeTopVram),
        );
        let snapshot = service.snapshot(&[], &MonitorConfig::default());
        let top = snapshot.vram.top_process.as_ref().expect("top process reported");
        assert_eq!(top.name.as_deref(), Some("chrome.exe"));
        assert_eq!(top.pid, Some(4242));
        assert_eq!(top.used_bytes, 3_000_000_000);
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["vram"]["top_process"]["name"], "chrome.exe");
        assert_eq!(json["vram"]["top_process"]["used_bytes"], 3_000_000_000u64);
    }

    #[test]
    fn snapshot_top_process_stays_none_when_the_reader_cannot_tell() {
        let hardware = FakeHardware(HardwareReadout::default());
        let service = MonitorService::new(
            Arc::new(hardware),
            Arc::new(FakeProbe::new(Vec::new())),
            Arc::new(FakeVram(HashMap::new())),
        );
        let snapshot = service.snapshot(&[], &MonitorConfig::default());
        assert!(snapshot.vram.top_process.is_none());
        let json = serde_json::to_value(&snapshot).unwrap();
        assert!(json["vram"]["top_process"].is_null());
    }

}
