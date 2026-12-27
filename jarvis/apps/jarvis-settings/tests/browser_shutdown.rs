//! Real-binary check: the browser-only settings server stops the headless
//! engine it started when it gets SIGTERM (a plain `kill`), instead of leaving
//! the engine running after the settings process exits.

#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

struct Harness {
    child: Child,
    engine_pid: Option<u32>,
    _dir: tempfile::TempDir,
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(pid) = self.engine_pid {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn request(port: u16, method: &str, path: &str) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).unwrap();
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

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn process_alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[test]
fn sigterm_to_browser_settings_stops_the_engine_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("Home With Space");
    let config_home = profile.join(".config");
    let data_home = profile.join(".local/share");
    let config_dir = config_home.join("Jarvis");
    let models = data_home.join("Jarvis/models");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&models).unwrap();

    let script = dir.path().join("fake-llama-server");
    write_script(&script, "#!/bin/sh\nexec sleep 30\n");
    let model = models.join("fake.gguf");
    std::fs::write(&model, b"GGUF").unwrap();
    let engine_port = free_port();
    let settings_port = free_port();
    let settings = json!({
        "models_dir": models,
        "llama_server_path": script,
        "engine": {
            "port": engine_port,
            "context_tokens": 8192,
            "model_path": model
        },
        "setup": { "completed": true }
    });
    std::fs::write(config_dir.join("settings.json"), settings.to_string()).unwrap();

    let child = Command::new(env!("CARGO_BIN_EXE_jarvis-settings"))
        .args(["--open", "--host", "127.0.0.1", "--port", &settings_port.to_string()])
        .env("JARVIS_SETTINGS_NO_BROWSER", "1")
        .env("HOME", &profile)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_DATA_HOME", &data_home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start jarvis-settings --open");
    let mut harness = Harness {
        child,
        engine_pid: None,
        _dir: dir,
    };

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if TcpStream::connect(("127.0.0.1", settings_port)).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "jarvis-settings did not start");
        std::thread::sleep(Duration::from_millis(25));
    }
    let (status, health) = request(settings_port, "GET", "/api/health");
    assert_eq!(status, 200, "{health}");

    let (status, started) = request(settings_port, "POST", "/api/engine/start");
    assert_eq!(status, 200, "{started}");
    let engine_pid = loop {
        let (_, state) = request(settings_port, "GET", "/api/state");
        if state["engine"]["state"] == "running" {
            let pid = state["engine"]["pid"].as_u64().expect("running engine pid") as u32;
            break pid;
        }
        assert!(
            Instant::now() < deadline,
            "engine never started: {state}"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    harness.engine_pid = Some(engine_pid);
    assert!(process_alive(engine_pid), "engine should be running before SIGTERM");

    let sent = Command::new("kill")
        .args(["-TERM", &harness.child.id().to_string()])
        .status()
        .expect("send SIGTERM");
    assert!(sent.success(), "kill -TERM failed");

    let exited = loop {
        if let Some(status) = harness.child.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "jarvis-settings did not exit after SIGTERM"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(
        exited.success(),
        "jarvis-settings should exit cleanly after stopping its engine: {exited}"
    );

    let stop_deadline = Instant::now() + Duration::from_secs(5);
    while process_alive(engine_pid) {
        assert!(
            Instant::now() < stop_deadline,
            "engine {engine_pid} is still running after jarvis-settings exited"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    let log = std::fs::read_to_string(config_dir.join("engine.log")).unwrap_or_default();
    assert!(log.contains("Engine stopped."), "engine log did not record the stop: {log}");

    // The settings port is closed after shutdown.
    assert!(
        TcpStream::connect_timeout(
            &format!("127.0.0.1:{settings_port}").parse().unwrap(),
            Duration::from_millis(200)
        )
        .is_err(),
        "settings server should stop listening after SIGTERM"
    );
}
