//! Checks that the native window helper is built as a GUI program on Windows
//! and that the Linux helper binary starts and can serve its page in browser
//! mode without a desktop session.

#![cfg(any(windows, target_os = "linux"))]

use std::process::Command;

#[cfg(windows)]
#[test]
fn window_helper_uses_the_windows_gui_subsystem() {
    let exe = env!("CARGO_BIN_EXE_jarvis-settings-window");
    let bytes = std::fs::read(exe).expect("read jarvis-settings-window.exe");
    assert!(bytes.len() > 0x100);
    assert_eq!(&bytes[0..2], b"MZ");
    let pe = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&bytes[pe..pe + 4], b"PE\0\0");
    let optional_header = pe + 24;
    let subsystem = u16::from_le_bytes(
        bytes[optional_header + 68..optional_header + 70]
            .try_into()
            .unwrap(),
    );
    assert_eq!(
        subsystem, 2,
        "jarvis-settings-window.exe must use the GUI subsystem so no terminal opens"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_window_helper_starts_and_prints_usage() {
    let output = Command::new(env!("CARGO_BIN_EXE_jarvis-settings-window"))
        .arg("--help")
        .output()
        .expect("run jarvis-settings-window --help");
    assert!(output.status.success(), "helper --help failed: {:?}", output.status);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("Usage: jarvis-settings"), "{text}");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_window_helper_open_mode_serves_page_without_webkit_display() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let dir = std::env::temp_dir().join(format!("jarvis-window-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let config_home = dir.join("config");
    let data_home = dir.join("data");
    let mut child = Command::new(env!("CARGO_BIN_EXE_jarvis-settings-window"))
        .args(["--host", "127.0.0.1", "--port", &port.to_string(), "--open"])
        .env("JARVIS_SETTINGS_NO_BROWSER", "1")
        .env("HOME", dir.as_path())
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_DATA_HOME", &data_home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start window helper in browser mode");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            stream
                .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            if response.starts_with("HTTP/1.1 200") {
                assert!(response.contains("Jarvis Settings"), "page body missing");
                break;
            }
        }
        assert!(Instant::now() < deadline, "window helper page did not load");
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}
