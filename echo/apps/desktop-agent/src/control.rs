//! Echo's loopback control port: a random port on 127.0.0.1, and an
//! endpoint file `control-<port>.json` in Jarvis's settings folder holding
//! that port and a per-run token. One JSON line in, one JSON line out, per connection. Same
//! wire as Echo, so Workspaces' `EchoAgent` and Echo's MCP server work
//! with either brain.

use crate::Brain;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `%APPDATA%\Jarvis\control-<port>.json` (or the Linux equivalent beside
/// `settings.json`). Falls back to the old `~/.freefall` folder if needed.
pub fn endpoint_path(port: u16) -> Option<PathBuf> {
    if let Ok(paths) = jarvis_settings::settings::Paths::default_paths() {
        if let Some(dir) = paths.config_file.parent() {
            return Some(dir.join(format!("control-{port}.json")));
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(
        PathBuf::from(home)
            .join(".freefall")
            .join(format!("control-{port}.json")),
    )
}

#[derive(Clone, Debug)]
pub struct ControlClient {
    endpoint: PathBuf,
    timeout: Duration,
    voice_drive: bool,
}

impl ControlClient {
    pub fn new(endpoint: PathBuf) -> Self {
        Self {
            endpoint,
            timeout: Duration::from_secs(5),
            voice_drive: false,
        }
    }

    /// Ask for Drive for every task from here on. Only for tasks the person
    /// speaks; the brain still refuses unless `echo.voice_drive` is on.
    pub fn with_voice_drive(mut self) -> Self {
        self.voice_drive = true;
        self
    }

    pub fn from_env() -> Result<Self, String> {
        let port = match std::env::var("FREEFALL_PORT") {
            Ok(value) => value
                .parse::<u16>()
                .ok()
                .filter(|port| *port != 0)
                .ok_or_else(|| "FREEFALL_PORT must be a non-zero TCP port".to_string())?,
            Err(std::env::VarError::NotPresent) => 8765,
            Err(error) => return Err(format!("FREEFALL_PORT is not readable: {error}")),
        };
        let endpoint =
            endpoint_path(port).ok_or_else(|| "could not find your user folder".to_string())?;
        Ok(Self::new(endpoint))
    }

    pub fn call(&self, request: Value) -> Result<Value, String> {
        self.call_with_timeout(request, self.timeout)
    }

    pub fn run_task(&self, text: &str) -> Result<Value, String> {
        self.call(if self.voice_drive {
            json!({"op": "run_task", "text": text, "mode": "drive", "origin": "voice"})
        } else {
            json!({"op": "run_task", "text": text, "mode": "guide"})
        })
    }

    pub fn task_status(&self, id: u64) -> Result<Value, String> {
        self.call_with_timeout(
            json!({"op": "task_status", "id": id}),
            self.timeout.min(Duration::from_secs(1)),
        )
    }

    /// Waits with the task while the person talks. Null when nothing waits.
    pub fn hold(&self) -> Result<Value, String> {
        self.call(json!({"op": "hold", "origin": "voice"}))
    }

    /// Plans a spoken task while the person may still talk. `started`
    /// is true once its first step, opening something, runs.
    pub fn prepare(&self, task: &str) -> Result<Value, String> {
        self.call(json!({"op": "prepare", "text": task, "origin": "voice"}))
    }

    /// Changes the task by voice, or goes on when `said` is empty. Null when
    /// there is nothing to change.
    pub fn change(&self, said: &str) -> Result<Value, String> {
        self.call(json!({"op": "change", "text": said, "origin": "voice"}))
    }

    pub fn stop(&self) -> Result<Value, String> {
        self.call(json!({"op": "stop"}))
    }

    /// True when Echo has a task that is running or waiting for the person.
    pub fn active_task(&self) -> Result<bool, String> {
        let value = self.call_with_timeout(
            json!({"op": "tasks"}),
            self.timeout.min(Duration::from_secs(1)),
        )?;
        Ok(value.as_array().is_some_and(|tasks| {
            tasks.iter().any(|task| {
                matches!(
                    task.get("state").and_then(Value::as_str),
                    Some("running" | "paused")
                )
            })
        }))
    }

    /// Stops every mouse and keyboard action at once.
    pub fn freeze(&self) -> Result<Value, String> {
        self.call(json!({"op": "freeze"}))
    }

    /// Lets Echo go on after a freeze.
    pub fn resume(&self) -> Result<Value, String> {
        self.call(json!({"op": "resume"}))
    }

    fn call_with_timeout(&self, request: Value, timeout: Duration) -> Result<Value, String> {
        let file =
            File::open(&self.endpoint).map_err(|_| "Desktop Agent is not running".to_string())?;
        let mut bytes = Vec::new();
        file.take(4097)
            .read_to_end(&mut bytes)
            .map_err(|_| "Desktop Agent endpoint could not be read".to_string())?;
        if bytes.len() > 4096 {
            return Err("Desktop Agent endpoint is too large".into());
        }
        let endpoint: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "Desktop Agent endpoint is invalid".to_string())?;
        let port = endpoint
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port != 0)
            .ok_or_else(|| "Desktop Agent endpoint has no valid port".to_string())?;
        let token = endpoint
            .get("token")
            .and_then(Value::as_str)
            .filter(|token| {
                !token.is_empty() && token.len() <= 512 && !token.chars().any(|ch| ch.is_control())
            })
            .ok_or_else(|| "Desktop Agent endpoint has no valid token".to_string())?;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut stream = TcpStream::connect_timeout(&address, timeout)
            .map_err(|_| "Desktop Agent is not running".to_string())?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|error| error.to_string())?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|error| error.to_string())?;
        let mut request = request;
        let object = request
            .as_object_mut()
            .ok_or_else(|| "Desktop Agent request must be an object".to_string())?;
        object.insert("token".into(), json!(token));
        let mut line = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
        if line.len() > 256 * 1024 {
            return Err("Desktop Agent request is too large".into());
        }
        line.push(b'\n');
        stream
            .write_all(&line)
            .map_err(|error| format!("could not reach Desktop Agent: {error}"))?;
        let mut reply = String::new();
        BufReader::new(stream.take(256 * 1024 + 1))
            .read_line(&mut reply)
            .map_err(|error| format!("Desktop Agent did not answer: {error}"))?;
        if reply.len() > 256 * 1024 {
            return Err("Desktop Agent reply is too large".into());
        }
        let reply: Value = serde_json::from_str(&reply)
            .map_err(|_| "Desktop Agent sent an unreadable answer".to_string())?;
        if reply.get("error").and_then(Value::as_str) == Some("unauthorized") {
            return Err("Desktop Agent endpoint is stale or unauthorized".into());
        }
        if let Some(error) = reply.get("error").and_then(Value::as_str) {
            return Err(format!("Desktop Agent refused: {error}"));
        }
        reply
            .get("value")
            .cloned()
            .ok_or_else(|| "Desktop Agent reply has no value".to_string())
    }
}

pub fn new_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("OS random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Removes the endpoint file when dropped.
pub struct Endpoint {
    path: PathBuf,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// True when the endpoint file points at a port that still answers:
/// Echo (or another brain) is running, so we must not take over.
pub fn in_use(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    let Some(port) = v["port"].as_u64().and_then(|p| u16::try_from(p).ok()) else {
        return false;
    };
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).is_ok()
}

/// Bind, write the endpoint file atomically, return both.
pub fn bind(path: &Path, token: &str) -> Result<(TcpListener, Endpoint), String> {
    if in_use(path) {
        return Err("another agent brain (Echo?) is already running; close it first".into());
    }
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, json!({ "port": port, "token": token }).to_string())
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok((
        l,
        Endpoint {
            path: path.to_path_buf(),
        },
    ))
}

/// Answer one connection.
pub fn serve_one(stream: TcpStream, token: &str, brain: &Mutex<Brain>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    let Ok(read) = stream.try_clone() else { return };
    if BufReader::new(read.take(256 << 10))
        .read_line(&mut line)
        .is_err()
    {
        return;
    }
    let reply = match serde_json::from_str::<Value>(&line) {
        Ok(mut req) => {
            let presented = req.as_object_mut().and_then(|o| o.remove("token"));
            if presented
                .as_ref()
                .and_then(Value::as_str)
                .map(|t| ct_eq(t, token))
                != Some(true)
            {
                json!({ "error": "unauthorized" })
            } else {
                brain
                    .lock()
                    .map(|mut b| b.handle(&req))
                    .unwrap_or_else(|_| json!({ "error": "control request failed" }))
            }
        }
        Err(_) => json!({ "error": "control request failed" }),
    };
    let mut s = stream;
    let _ = s.write_all((reply.to_string() + "\n").as_bytes());
}

/// Serve forever, one thread per connection.
pub fn serve(l: TcpListener, token: String, brain: Brain) {
    let brain = Arc::new(Mutex::new(brain));
    let token = Arc::new(token);
    for s in l.incoming().flatten() {
        let (b, t) = (brain.clone(), token.clone());
        std::thread::spawn(move || serve_one(s, &t, &b));
    }
}

fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}
