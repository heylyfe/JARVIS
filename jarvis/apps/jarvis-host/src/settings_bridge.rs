//! Reads the live Monitor snapshot from the local Jarvis settings server.

use jarvis_settings::app::{http_request, DEFAULT_HOST, DEFAULT_PORT};
use serde_json::Value;

/// Where the GPU answer gets its numbers. None when the settings server is
/// not running or does not answer in time.
pub trait MonitorSource: Send + Sync {
    fn monitor(&self) -> Option<Value>;
}

pub struct SettingsMonitor;

impl MonitorSource for SettingsMonitor {
    fn monitor(&self) -> Option<Value> {
        let (status, body) = http_request(DEFAULT_HOST, DEFAULT_PORT, "GET", "/api/monitor", &[])?;
        if status != 200 {
            return None;
        }
        serde_json::from_str(&body).ok()
    }
}
