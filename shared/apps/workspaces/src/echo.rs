//! Adapter over Echo (https://github.com/deegolol/echo, MIT), a separate
//! per-user desktop agent. Echo's brain writes its loopback control port
//! and a per-run token to `%USERPROFILE%\.freefall\control-8765.json`;
//! we send one `run_task` line there, exactly as Echo's own MCP server does.
//! Nothing of Echo is linked or bundled: if Echo is not running, the step
//! fails with a plain message and nothing else happens.

use crate::project::DesktopAgent;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

/// Echo's modes that never need the user's on-screen consent. `Drive`
/// (Echo takes the mouse) is left out on purpose: only Echo's own app can
/// grant it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EchoMode {
    /// Echo points at what to click and says it; the user clicks. Default.
    Guide,
    /// Echo works in a background window without moving the user's mouse.
    Background,
    /// Plans only; nothing on screen changes. For previews and tests.
    DryRun,
}

impl EchoMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Guide => "guide",
            Self::Background => "background",
            Self::DryRun => "dry-run",
        }
    }
}

pub struct EchoAgent {
    pub endpoint: PathBuf,
    pub mode: EchoMode,
    pub timeout: Duration,
}

impl EchoAgent {
    /// Echo's default port (8765, or `FREEFALL_PORT`) under the user's
    /// profile, in Guide mode.
    pub fn new() -> Option<Self> {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
        let port = std::env::var("FREEFALL_PORT").unwrap_or_else(|_| "8765".into());
        Some(Self {
            endpoint: PathBuf::from(home)
                .join(".freefall")
                .join(format!("control-{port}.json")),
            mode: EchoMode::Guide,
            timeout: Duration::from_secs(5),
        })
    }

    fn call(&self, request: Value) -> Result<Value, String> {
        let not_running = || "Echo is not running; open Echo and try again".to_string();
        let text = std::fs::read_to_string(&self.endpoint).map_err(|_| not_running())?;
        let ep: Value = serde_json::from_str(&text).map_err(|_| not_running())?;
        let port = ep["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .ok_or_else(not_running)?;
        let token = ep["token"].as_str().ok_or_else(not_running)?;
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut stream =
            TcpStream::connect_timeout(&addr, self.timeout).map_err(|_| not_running())?;
        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(|e| e.to_string())?;
        let mut request = request;
        request["token"] = json!(token);
        let mut line = request.to_string();
        line.push('\n');
        stream
            .write_all(line.as_bytes())
            .map_err(|e| format!("could not reach Echo: {e}"))?;
        let mut reply = String::new();
        BufReader::new(stream)
            .read_line(&mut reply)
            .map_err(|e| format!("Echo did not answer: {e}"))?;
        let reply: Value = serde_json::from_str(&reply)
            .map_err(|_| "Echo sent an unreadable answer".to_string())?;
        if reply["error"] == "unauthorized" {
            return Err(not_running()); // endpoint file left by an older run
        }
        if let Some(e) = reply["error"].as_str() {
            return Err(format!("Echo refused: {e}"));
        }
        Ok(reply["value"].clone())
    }
}

impl DesktopAgent for EchoAgent {
    fn run_task(&mut self, task: &str) -> Result<String, String> {
        let mut request = json!({ "op": "run_task", "text": task, "mode": self.mode.as_str() });
        if let Some(name) = task.strip_prefix("macro:") {
            if name.is_empty()
                || name.chars().count() > 64
                || name.chars().any(|ch| ch.is_control())
            {
                return Err("Echo macro name is invalid".into());
            }
            request["macro"] = json!(name);
        }
        let value = self.call(request)?;
        Ok(match value.get("task_id").or_else(|| value.get("id")) {
            Some(id) => format!("Echo started task {id} ({})", self.mode.as_str()),
            None => format!("Echo started the task ({})", self.mode.as_str()),
        })
    }
}
