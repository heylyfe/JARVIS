//! Talks to the local Jarvis settings server: the live Monitor snapshot and
//! the managed engine's start and stop routes.

use jarvis_settings::app::{DEFAULT_HOST, DEFAULT_PORT};
use serde_json::Value;
use std::time::Duration;

const MONITOR_TIMEOUT: Duration = Duration::from_secs(3);
const ENGINE_TIMEOUT: Duration = Duration::from_secs(25);

/// Where game mode and the GPU answer get their numbers and actions. None
/// when the settings server is not running or does not answer in time.
pub trait MonitorSource: Send + Sync {
    fn monitor(&self) -> Option<Value>;

    /// Stops the engine Jarvis manages. Never touches any other process.
    fn engine_stop(&self) -> Result<(), String> {
        Err("The settings server is not available.".to_string())
    }

    /// Starts the engine Jarvis manages with the saved settings.
    fn engine_start(&self) -> Result<(), String> {
        Err("The settings server is not available.".to_string())
    }
}

pub struct SettingsMonitor;

impl SettingsMonitor {
    fn url(path: &str) -> String {
        format!("http://{DEFAULT_HOST}:{DEFAULT_PORT}{path}")
    }
}

impl MonitorSource for SettingsMonitor {
    fn monitor(&self) -> Option<Value> {
        let agent = ureq::AgentBuilder::new().timeout(MONITOR_TIMEOUT).build();
        agent
            .get(&Self::url("/api/monitor"))
            .call()
            .ok()?
            .into_json()
            .ok()
    }

    fn engine_stop(&self) -> Result<(), String> {
        engine_request("stop")
    }

    fn engine_start(&self) -> Result<(), String> {
        engine_request("start")
    }
}

fn engine_request(action: &str) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new().timeout(ENGINE_TIMEOUT).build();
    let result = agent
        .post(&SettingsMonitor::url(&format!("/api/engine/{action}")))
        .set("Content-Type", "application/json")
        .send_string("{}");
    match result {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(_, response)) => {
            let body = response.into_string().unwrap_or_default();
            let message = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_string))
                .filter(|message| !message.trim().is_empty())
                .unwrap_or_else(|| "The settings server refused the engine action.".to_string());
            if action == "start" && message.to_ascii_lowercase().contains("already running") {
                return Ok(());
            }
            Err(message)
        }
        Err(error) => Err(format!("The settings server is not answering: {error}.")),
    }
}
