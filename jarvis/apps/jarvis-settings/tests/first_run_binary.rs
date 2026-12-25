//! Starts the real `jarvis-settings` binary with a fresh HOME and no settings
//! file, then checks that the first-run setup screen is offered. The binary
//! must not pre-load and save settings before AppState, or the second load
//! would lose `created` and never show setup on a real first run.

#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

struct Server {
    child: Child,
    _dir: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn request(port: u16, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let payload = body.map(|value| value.to_string()).unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(payload.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, body) = response
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("no HTTP body in answer: {response:?}"));
    let status: u16 = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("bad HTTP status line: {headers:?}"));
    let value = serde_json::from_str(body)
        .unwrap_or_else(|error| panic!("{method} {path} did not return JSON ({error}): {body:?}"));
    (status, value)
}

#[test]
fn fresh_binary_offers_first_run_setup_and_keeps_defaults_on_skip() {
    let dir = tempfile::tempdir().unwrap();
    let config_home = dir.path().join("config");
    let data_home = dir.path().join("data");
    let config = config_home.join("Jarvis/settings.json");
    let port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_jarvis-settings"))
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .env("JARVIS_SETTINGS_NO_BROWSER", "1")
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_DATA_HOME", &data_home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start jarvis-settings");
    let server = Server {
        child,
        _dir: dir,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok()
            && request(port, "GET", "/api/health", None).0 == 200
        {
            break;
        }
        assert!(Instant::now() < deadline, "jarvis-settings did not start");
        std::thread::sleep(Duration::from_millis(50));
    }

    let (status, state) = request(port, "GET", "/api/state", None);
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["load_status"]["created"], true, "{state}");
    assert_eq!(state["setup"]["needed"], true, "{state}");
    assert_eq!(state["setup"]["completed"], false, "{state}");
    assert_eq!(state["brains"]["main"], "lfm3-1.7b");
    assert_eq!(state["brains"]["bigger"], "gemma4-12b");
    assert_eq!(state["echo"]["enabled"], false);
    assert!(config.is_file(), "fresh defaults were not saved");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert_eq!(saved["echo"]["enabled"], false);
    assert_eq!(saved["setup"]["completed"], false);

    // Skip keeps the sane defaults and never offers setup again.
    let (status, skipped) = request(port, "POST", "/api/setup/complete", None);
    assert_eq!(status, 200, "{skipped}");
    assert_eq!(skipped["setup"]["completed"], true);
    let (_, state) = request(port, "GET", "/api/state", None);
    assert_eq!(state["setup"]["needed"], false);
    assert_eq!(state["brains"]["main"], "lfm3-1.7b");
    assert_eq!(state["echo"]["enabled"], false);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert_eq!(saved["setup"]["completed"], true);
    assert_eq!(saved["main_brain"], "lfm3-1.7b");
    drop(server);
}
