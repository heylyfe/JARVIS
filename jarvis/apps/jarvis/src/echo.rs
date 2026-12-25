use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

use serde_json::{json, Value};

use crate::{
    adapters::{EchoPort, EchoReceipt, LaunchReceipt},
    cancellation::CancelToken,
    error::{CoreError, Result},
};

const MAX_ENDPOINT_BYTES: u64 = 4096;
const MAX_REPLY_BYTES: u64 = 64 * 1024;
const MAX_TOKEN_BYTES: usize = 512;

#[derive(Clone, Debug)]
pub struct EchoControl {
    endpoint: PathBuf,
    executable: Option<PathBuf>,
    timeout: Duration,
}

impl EchoControl {
    pub fn new(endpoint: PathBuf, executable: Option<PathBuf>, timeout: Duration) -> Result<Self> {
        if !endpoint.is_absolute() || endpoint.as_os_str().is_empty() {
            return Err(CoreError::InvalidInput(
                "Echo's control endpoint must be an absolute path".to_string(),
            ));
        }
        if executable
            .as_ref()
            .is_some_and(|path| !path.is_absolute() || path.as_os_str().is_empty())
        {
            return Err(CoreError::InvalidInput(
                "Echo's executable must be an absolute path".to_string(),
            ));
        }
        Ok(Self {
            endpoint,
            executable,
            timeout: timeout.clamp(Duration::from_millis(50), Duration::from_secs(5)),
        })
    }

    pub fn from_environment(executable: Option<PathBuf>) -> Result<Option<Self>> {
        let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
        else {
            return Ok(None);
        };
        let port = match std::env::var("FREEFALL_PORT") {
            Ok(value) => value
                .parse::<u16>()
                .ok()
                .filter(|port| *port != 0)
                .ok_or_else(|| {
                    CoreError::InvalidInput("FREEFALL_PORT must be a non-zero TCP port".to_string())
                })?,
            Err(std::env::VarError::NotPresent) => 8765,
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(CoreError::InvalidInput(
                    "FREEFALL_PORT must be valid Unicode".to_string(),
                ))
            }
        };
        let endpoint = PathBuf::from(home)
            .join(".freefall")
            .join(format!("control-{port}.json"));
        let executable = executable.or_else(default_executable);
        Ok(Some(Self::new(
            endpoint,
            executable,
            Duration::from_secs(2),
        )?))
    }

    fn read_endpoint(&self, cancel: &CancelToken) -> Result<(u16, String)> {
        cancel.check()?;
        let read = fs::File::open(&self.endpoint)
            .and_then(|file| {
                let mut bytes = Vec::new();
                file.take(MAX_ENDPOINT_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map(|_| bytes)
            })
            .map_err(|_| not_running())?;
        cancel.check()?;
        if read.len() as u64 > MAX_ENDPOINT_BYTES {
            return Err(not_running());
        }
        let endpoint: Value = serde_json::from_slice(&read).map_err(|_| not_running())?;
        let port = endpoint
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port != 0)
            .ok_or_else(not_running)?;
        let token = endpoint
            .get("token")
            .and_then(Value::as_str)
            .filter(|token| {
                !token.is_empty()
                    && token.len() <= MAX_TOKEN_BYTES
                    && !token.chars().any(char::is_control)
            })
            .ok_or_else(not_running)?
            .to_string();
        Ok((port, token))
    }

    fn call(&self, task: &str, cancel: &CancelToken) -> Result<Value> {
        let (port, token) = self.read_endpoint(cancel)?;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut stream = match TcpStream::connect_timeout(&address, self.timeout) {
            Ok(stream) => stream,
            Err(_) => {
                cancel.check()?;
                return Err(not_running());
            }
        };
        cancel.check()?;
        stream
            .set_read_timeout(Some(self.timeout))
            .and_then(|_| stream.set_write_timeout(Some(self.timeout)))
            .map_err(|error| {
                CoreError::ToolFailed(format!("Cannot configure Echo I/O: {error}"))
            })?;
        let request = json!({
            "op": "run_task",
            "text": task,
            "mode": "guide",
            "token": token,
        });
        let mut line = request.to_string();
        line.push('\n');
        if line.len() > MAX_REPLY_BYTES as usize {
            return Err(CoreError::InvalidArguments(
                "Echo screen task exceeds the control-wire bound".to_string(),
            ));
        }
        if let Err(error) = stream.write_all(line.as_bytes()) {
            cancel.check()?;
            return Err(CoreError::ToolFailed(format!(
                "Could not reach Echo: {error}"
            )));
        }
        cancel.check()?;
        let mut reply = String::new();
        let read = stream
            .try_clone()
            .map_err(|error| CoreError::ToolFailed(format!("Cannot read Echo reply: {error}")))?;
        if let Err(error) = BufReader::new(read)
            .take(MAX_REPLY_BYTES + 1)
            .read_line(&mut reply)
        {
            cancel.check()?;
            return Err(CoreError::ToolFailed(format!(
                "Echo did not answer: {error}"
            )));
        }
        cancel.check()?;
        if reply.is_empty() || reply.len() as u64 > MAX_REPLY_BYTES {
            return Err(CoreError::ToolFailed(
                "Echo sent an empty or oversized answer".to_string(),
            ));
        }
        let reply: Value = serde_json::from_str(&reply)
            .map_err(|_| CoreError::ToolFailed("Echo sent an unreadable answer".to_string()))?;
        if reply.get("error").and_then(Value::as_str) == Some("unauthorized") {
            return Err(not_running());
        }
        if let Some(error) = reply.get("error") {
            return Err(CoreError::ToolFailed(format!(
                "Echo refused: {}",
                clean_error(error)
            )));
        }
        reply
            .get("value")
            .cloned()
            .ok_or_else(|| CoreError::ToolFailed("Echo reply is missing its value".to_string()))
    }
}

impl EchoPort for EchoControl {
    fn run_task(&self, task: &str, cancel: &CancelToken) -> Result<EchoReceipt> {
        if task.trim().is_empty()
            || task.chars().count() > 4096
            || task.chars().any(char::is_control)
        {
            return Err(CoreError::InvalidArguments(
                "Echo screen task must be 1..=4096 non-control characters".to_string(),
            ));
        }
        let value = self.call(task.trim(), cancel)?;
        let task_id = receipt_task_id(&value).ok_or_else(|| {
            CoreError::ToolFailed("Echo acknowledgement is missing a valid task ID".to_string())
        })?;
        let outcome = value.get("outcome").and_then(Value::as_str).map(clean_text);
        Ok(EchoReceipt {
            task_id,
            outcome,
            synthetic: false,
        })
    }

    fn start(&self, cancel: &CancelToken) -> Result<LaunchReceipt> {
        cancel.check()?;
        let executable = self
            .executable
            .as_ref()
            .filter(|path| path.is_file())
            .ok_or_else(|| {
                CoreError::ToolUnavailable(
                    "Echo is not running; start it per-user yourself or configure --echo-executable".to_string(),
                )
            })?;
        Command::new(executable)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                CoreError::ToolFailed(format!(
                    "Could not start Echo for the current user: {error}"
                ))
            })?;
        Ok(LaunchReceipt {
            detail: "Echo process spawn succeeded; readiness and window state are unknown"
                .to_string(),
            synthetic: false,
        })
    }

    fn can_start(&self) -> bool {
        self.executable.as_ref().is_some_and(|path| path.is_file())
    }
}

fn receipt_task_id(value: &Value) -> Option<String> {
    match value.get("task_id").or_else(|| value.get("id"))? {
        Value::Number(number) => number
            .as_u64()
            .filter(|id| *id != 0)
            .map(|id| id.to_string()),
        Value::String(id) => {
            let id = clean_text(id);
            (!id.is_empty() && id != "0" && id.len() <= 128).then_some(id)
        }
        _ => None,
    }
}

fn default_executable() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|root| {
        PathBuf::from(root)
            .join("Echo")
            .join("app")
            .join("Echo.exe")
    })
}

fn not_running() -> CoreError {
    CoreError::EchoNotRunning(
        "Echo is not running; no current per-user control endpoint answered".to_string(),
    )
}

fn clean_error(value: &Value) -> String {
    value
        .as_str()
        .map(clean_text)
        .unwrap_or_else(|| "unknown control error".to_string())
}

fn clean_text(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(256)
        .collect::<String>()
        .trim()
        .to_string()
}
