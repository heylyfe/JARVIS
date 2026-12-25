//! Release-zip check: the copied `jarvis-settings` binary must run from a
//! folder with a space in its name, with another working directory and no
//! files from the source tree beside it. Its page, script and first-run setup
//! must all come from the binary itself. Runs on Linux and Windows.

#![cfg(any(target_os = "linux", windows))]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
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

fn get(port: u16, path: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, body) = response
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("no HTTP body for {path}: {response:?}"));
    let status: u16 = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("bad HTTP status line for {path}: {headers:?}"));
    (status, headers.to_string(), body.to_string())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => {
            let a = a.to_string_lossy().replace('\\', "/");
            let b = b.to_string_lossy().replace('\\', "/");
            a.eq_ignore_ascii_case(&b)
        }
        _ => false,
    }
}

#[test]
fn release_binary_runs_alone_in_a_folder_with_spaces_from_another_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("Nate Smith");
    let app_dir = profile.join("Installed Jarvis");
    let cwd = profile.join("Some Other Folder");
    std::fs::create_dir_all(&app_dir).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();

    let exe_name = if cfg!(windows) {
        "jarvis-settings.exe"
    } else {
        "jarvis-settings"
    };
    let exe: PathBuf = app_dir.join(exe_name);
    std::fs::copy(env!("CARGO_BIN_EXE_jarvis-settings"), &exe)
        .expect("copy the settings binary to the spaced folder");
    assert!(exe.to_string_lossy().contains(' '), "test path must have a space");

    let mut command = Command::new(&exe);
    let port = free_port();
    command
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .current_dir(&cwd)
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let config_path: PathBuf;
    #[cfg(windows)]
    {
        let appdata = profile.join("AppData").join("Roaming");
        let local = profile.join("AppData").join("Local");
        std::fs::create_dir_all(&appdata).unwrap();
        std::fs::create_dir_all(&local).unwrap();
        command
            .env("APPDATA", &appdata)
            .env("LOCALAPPDATA", &local)
            .env("USERPROFILE", &profile)
            .env("HOME", &profile);
        config_path = appdata.join("Jarvis").join("settings.json");
    }
    #[cfg(not(windows))]
    {
        let config_home = profile.join(".config");
        let data_home = profile.join(".local").join("share");
        std::fs::create_dir_all(&config_home).unwrap();
        std::fs::create_dir_all(&data_home).unwrap();
        command
            .env("HOME", &profile)
            .env("XDG_CONFIG_HOME", &config_home)
            .env("XDG_DATA_HOME", &data_home);
        config_path = config_home.join("Jarvis").join("settings.json");
    }
    let child = command.spawn().expect("start jarvis-settings");
    let server = Server { child, _dir: dir };
    assert!(!config_path.exists(), "settings file must not exist yet");
    assert!(config_path.to_string_lossy().contains(' '));

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            if let (200, _, _) = get(port, "/api/health") {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "copied jarvis-settings did not start from {}",
            exe.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let (status, _, body) = get(port, "/api/state");
    assert_eq!(status, 200, "{body}");
    let state: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(state["setup"]["needed"], true, "{state}");
    assert_eq!(state["setup"]["completed"], false, "{state}");
    assert_eq!(state["echo"]["enabled"], false, "{state}");
    let reported = Path::new(state["paths"]["settings_file"].as_str().unwrap());
    assert!(
        same_file(reported, &config_path),
        "settings file {} is not {}",
        reported.display(),
        config_path.display()
    );
    assert!(config_path.is_file(), "fresh defaults were not saved beside the copied binary");

    // The page and its script are embedded in the binary: no assets folder is
    // needed beside the exe, and no relative path from the cwd is used.
    let (status, headers, html) = get(port, "/");
    assert_eq!(status, 200, "{html}");
    assert!(headers.to_ascii_lowercase().contains("text/html"));
    assert!(html.contains("<!doctype html>"));
    assert!(html.contains("--accent-fill:"), "token CSS missing");
    assert!(!html.contains("/*__TOKENS__*/"), "token placeholder left in page");
    assert!(html.contains("/assets/app.js"));
    let (status, headers, script) = get(port, "/assets/app.js");
    assert_eq!(status, 200, "{script}");
    assert!(headers.to_ascii_lowercase().contains("text/javascript"));
    assert!(script.contains("fetch("), "page script looks empty");
    drop(server);
}
