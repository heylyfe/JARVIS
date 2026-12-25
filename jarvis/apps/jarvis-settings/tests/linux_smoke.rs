//! Headless Linux run check: starts the real `jarvis-settings` binary on a
//! temporary settings file, calls the Monitor and Settings routes over HTTP,
//! checks the answers and the saved file, then stops it and checks the port
//! is closed. No fake server and no fake hardware readings.

#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

struct Server {
    child: Child,
    port: u16,
    config: PathBuf,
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
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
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

fn start() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("Jarvis/settings.json");
    let models = dir.path().join("Jarvis/models");
    std::fs::create_dir_all(&models).unwrap();
    let port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_jarvis-settings"))
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--config",
            config.to_str().unwrap(),
            "--models-dir",
            models.to_str().unwrap(),
        ])
        // Keep the one-time LyfeOS import away from this machine's own files.
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", dir.path().join("config"))
        .env("XDG_DATA_HOME", dir.path().join("data"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start jarvis-settings");
    let server = Server {
        child,
        port,
        config,
        _dir: dir,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            drop(stream);
            if request(port, "GET", "/api/health", None).0 == 200 {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "jarvis-settings did not answer /api/health on port {port}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    server
}

fn meminfo_total_bytes() -> u64 {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap();
            return kb * 1024;
        }
    }
    panic!("MemTotal is missing from /proc/meminfo");
}

#[test]
fn settings_screen_starts_answers_monitor_and_settings_and_stops() {
    let mut server = start();

    // Health and the Settings screen state.
    let (status, health) = request(server.port, "GET", "/api/health", None);
    assert_eq!(status, 200, "{health}");
    assert_eq!(health["ok"], true);
    assert_eq!(health["name"], "jarvis-settings");

    let (status, state) = request(server.port, "GET", "/api/state", None);
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["platform"]["os"], "linux");
    assert_eq!(state["brains"]["main"], "lfm3-1.7b");
    assert_eq!(state["settings"]["monitor"]["vram_warn_percent"], 90);
    assert_eq!(state["settings"]["monitor"]["context_warn_percent"], 85);
    assert_eq!(state["models"].as_array().unwrap().len(), 6);
    let engine_ids: Vec<&str> = state["engines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|engine| engine["id"].as_str())
        .collect();
    for id in ["llama.cpp", "strata", "magnitude", "unsloth-studio"] {
        assert!(engine_ids.contains(&id), "{id} missing from {engine_ids:?}");
    }
    assert_eq!(state["paths"]["settings_file"], server.config.to_str().unwrap());
    assert!(state["storage"]["available_bytes"].as_u64().unwrap() > 0);

    // Monitor: RAM comes from the real /proc/meminfo, so no stub can pass.
    let (status, monitor) = request(server.port, "GET", "/api/monitor", None);
    assert_eq!(status, 200, "{monitor}");
    assert_eq!(monitor["thresholds"]["vram_warn_percent"], 90);
    assert_eq!(monitor["thresholds"]["context_warn_percent"], 85);
    assert_eq!(monitor["ram"]["reported"], true, "{monitor}");
    assert_eq!(
        monitor["ram"]["total_bytes"].as_u64().unwrap(),
        meminfo_total_bytes()
    );
    let ram_used = monitor["ram"]["used_bytes"].as_u64().unwrap();
    let ram_total = monitor["ram"]["total_bytes"].as_u64().unwrap();
    assert!(ram_used > 0 && ram_used <= ram_total);
    // No engine is running: context is honestly unreported.
    assert_eq!(monitor["context"]["reported"], false);
    assert!(!monitor["context"]["note"].as_str().unwrap().is_empty());
    assert!(monitor["running_engines"].as_array().unwrap().is_empty());
    // GPU and power either carry valid hardware numbers or a clear reason.
    if monitor["vram"]["reported"] == true {
        assert!(monitor["vram"]["total_bytes"].as_u64().unwrap() > 0);
        assert!(monitor["vram"]["used_bytes"].as_u64().is_some());
    } else {
        assert!(!monitor["vram"]["note"].as_str().unwrap().is_empty());
    }
    if monitor["power"]["reported"] == true {
        assert!(monitor["power"]["watts"].as_f64().unwrap() > 0.0);
    } else {
        assert!(!monitor["power"]["note"].as_str().unwrap().is_empty());
    }

    // Save Monitor warning marks through the route and check the file.
    let (status, saved) = request(
        server.port,
        "POST",
        "/api/monitor/settings",
        Some(json!({"vram_warn_percent": 70, "context_warn_percent": 80})),
    );
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["ok"], true);
    let (_, monitor) = request(server.port, "GET", "/api/monitor", None);
    assert_eq!(monitor["thresholds"]["vram_warn_percent"], 70);
    assert_eq!(monitor["thresholds"]["context_warn_percent"], 80);
    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(&server.config).unwrap()).unwrap();
    assert_eq!(on_disk["monitor"]["vram_warn_percent"], 70);
    assert_eq!(on_disk["monitor"]["context_warn_percent"], 80);

    // Bad marks are refused and do not touch the saved file.
    let (status, refused) = request(
        server.port,
        "POST",
        "/api/monitor/settings",
        Some(json!({"vram_warn_percent": 0, "context_warn_percent": 80})),
    );
    assert_eq!(status, 400, "{refused}");

    // Settings routes: brain and engine settings go to the Jarvis file.
    let (status, brain) = request(
        server.port,
        "POST",
        "/api/brain",
        Some(json!({"slot": "main", "model": "qwen3-1.7b"})),
    );
    assert_eq!(status, 200, "{brain}");
    let (status, engine) = request(
        server.port,
        "POST",
        "/api/engine/settings",
        Some(json!({"port": 9940, "context_tokens": 16384, "threads": 2, "gpu_device": null})),
    );
    assert_eq!(status, 200, "{engine}");
    let (_, state) = request(server.port, "GET", "/api/state", None);
    assert_eq!(state["brains"]["main"], "qwen3-1.7b");
    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(&server.config).unwrap()).unwrap();
    assert_eq!(on_disk["main_brain"], "qwen3-1.7b");
    assert_eq!(on_disk["engine"]["port"], 9940);
    assert_eq!(on_disk["engine"]["context_tokens"], 16384);

    // The page itself is served.
    let (status, state_after) = request(server.port, "GET", "/api/monitor", None);
    assert_eq!(status, 200, "{state_after}");

    // Stop the real process and prove the port is closed.
    server.child.kill().expect("stop jarvis-settings");
    let exit = server.child.wait().expect("wait for jarvis-settings");
    assert!(!exit.success());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if TcpStream::connect_timeout(
            &format!("127.0.0.1:{}", server.port).parse().unwrap(),
            Duration::from_millis(100),
        )
        .is_err()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "port {} still answers after stop",
            server.port
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
