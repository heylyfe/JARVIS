//! Sends the "undo last action" request to Echo's loopback control port.
//! Uses the same `control-<port>.json` endpoint in Jarvis's settings folder
//! as the desktop agent.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(3);

/// `control-<FREEFALL_PORT or 8765>.json` beside Jarvis's settings file.
pub fn default_endpoint() -> PathBuf {
    let port = std::env::var("FREEFALL_PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .unwrap_or(8765);
    if let Ok(paths) = crate::settings::Paths::default_paths() {
        if let Some(dir) = paths.config_file.parent() {
            return dir.join(format!("control-{port}.json"));
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let base = home.map(PathBuf::from).unwrap_or_default();
    base.join(".freefall").join(format!("control-{port}.json"))
}

/// Asks Echo to undo the last action of a job. Errors already read as
/// "cannot undo this one: ..." when Echo refuses.
pub fn request_undo(endpoint: &Path, task_id: u64) -> Result<Value, String> {
    control_call(endpoint, json!({ "op": "undo_job", "id": task_id }))
}

/// Asks Echo to stop its running screen task before Jarvis exits, so no
/// click continues after the settings process is gone.
pub fn request_stop(endpoint: &Path) -> Result<Value, String> {
    control_call(endpoint, json!({ "op": "stop" }))
}

fn control_call(endpoint_file: &Path, request: Value) -> Result<Value, String> {
    let file = std::fs::File::open(endpoint_file)
        .map_err(|_| "Desktop Agent is not running.".to_string())?;
    let mut bytes = Vec::new();
    file.take(4097)
        .read_to_end(&mut bytes)
        .map_err(|_| "Desktop Agent endpoint could not be read.".to_string())?;
    if bytes.len() > 4096 {
        return Err("Desktop Agent endpoint is too large.".into());
    }
    let endpoint: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Desktop Agent endpoint is invalid.".to_string())?;
    let port = endpoint
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
        .ok_or_else(|| "Desktop Agent endpoint has no valid port.".to_string())?;
    let token = endpoint
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| {
            !token.is_empty() && token.len() <= 512 && !token.chars().any(char::is_control)
        })
        .ok_or_else(|| "Desktop Agent endpoint has no valid token.".to_string())?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)
        .map_err(|_| "Desktop Agent is not running.".to_string())?;
    stream.set_read_timeout(Some(TIMEOUT)).map_err(|error| error.to_string())?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(|error| error.to_string())?;
    let mut request = request;
    let object = request
        .as_object_mut()
        .ok_or_else(|| "Desktop Agent request must be an object.".to_string())?;
    object.insert("token".into(), json!(token));
    let mut line = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    line.push(b'\n');
    stream
        .write_all(&line)
        .map_err(|error| format!("could not reach Desktop Agent: {error}"))?;
    let mut reply = String::new();
    BufReader::new(stream.take(256 * 1024 + 1))
        .read_line(&mut reply)
        .map_err(|error| format!("Desktop Agent did not answer: {error}"))?;
    if reply.len() > 256 * 1024 {
        return Err("Desktop Agent reply is too large.".into());
    }
    let reply: Value = serde_json::from_str(&reply)
        .map_err(|_| "Desktop Agent sent an unreadable answer.".to_string())?;
    if reply.get("error").and_then(Value::as_str) == Some("unauthorized") {
        return Err("Desktop Agent endpoint is stale or unauthorized.".into());
    }
    if let Some(error) = reply.get("error").and_then(Value::as_str) {
        return Err(error.to_string());
    }
    Ok(reply.get("value").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc;

    #[test]
    fn undo_request_reaches_the_desktop_agent_with_its_token() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = dir.path().join("control-8765.json");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(&endpoint, serde_json::json!({"port": port, "token": "secret-token"}).to_string()).unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            tx.send(request).unwrap();
            stream
                .write_all(b"{\"value\":{\"undo\":\"sent\",\"message\":\"This clears the typed text.\"}}\n")
                .unwrap();
        });
        let value = request_undo(&endpoint, 42).unwrap();
        worker.join().unwrap();
        let request = rx.recv().unwrap();
        assert_eq!(request["op"], "undo_job");
        assert_eq!(request["id"], 42);
        assert_eq!(request["token"], "secret-token");
        assert_eq!(value["undo"], "sent");
        assert_eq!(value["message"], "This clears the typed text.");
    }

    #[test]
    fn stop_request_reaches_the_desktop_agent_with_its_token() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = dir.path().join("control-8765.json");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(&endpoint, serde_json::json!({"port": port, "token": "stop-token"}).to_string()).unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            tx.send(request).unwrap();
            stream.write_all(b"{\"value\":{\"stopped\":true}}\n").unwrap();
        });
        let value = request_stop(&endpoint).unwrap();
        worker.join().unwrap();
        let request = rx.recv().unwrap();
        assert_eq!(request["op"], "stop");
        assert_eq!(request["token"], "stop-token");
        assert_eq!(value["stopped"], true);
        // A missing agent is a plain error, never a panic on the quit path.
        assert!(request_stop(&endpoint.with_extension("missing")).is_err());
    }

    #[test]
    fn a_refusal_is_passed_through_and_a_missing_agent_is_clear() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = dir.path().join("control-8765.json");
        assert!(request_undo(&endpoint, 1).unwrap_err().contains("not running"));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(&endpoint, serde_json::json!({"port": port, "token": "t"}).to_string()).unwrap();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            stream
                .write_all(b"{\"error\":\"cannot undo this one: I opened Notepad\"}\n")
                .unwrap();
        });
        let error = request_undo(&endpoint, 2).unwrap_err();
        worker.join().unwrap();
        assert_eq!(error, "cannot undo this one: I opened Notepad");
    }
}
