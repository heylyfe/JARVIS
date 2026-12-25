use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::Duration;
use workspaces_core::{DenyList, DesktopAgent, EchoAgent, EchoMode};

fn agent(dir: &std::path::Path) -> EchoAgent {
    EchoAgent {
        endpoint: dir.join("control-8765.json"),
        mode: EchoMode::Guide,
        timeout: Duration::from_secs(2),
    }
}

fn fake_echo(reply: &'static str) -> (tempdir::Dir, std::thread::JoinHandle<String>) {
    let dir = tempdir::Dir::new();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::fs::write(
        dir.0.join("control-8765.json"),
        format!(r#"{{"port": {port}, "token": "secret"}}"#),
    )
    .unwrap();
    let h = std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        let mut line = String::new();
        BufReader::new(s.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        (&s).write_all(reply.as_bytes()).unwrap();
        line
    });
    (dir, h)
}

mod tempdir {
    pub struct Dir(pub std::path::PathBuf);
    impl Dir {
        pub fn new() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let p = std::env::temp_dir().join(format!(
                "ws-echo-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn sends_run_task_in_guide_mode_with_token() {
    let (dir, h) = fake_echo("{\"value\": {\"task_id\": 7}}\n");
    let out = agent(&dir.0).run_task("open my inbox").unwrap();
    assert_eq!(out, "Echo started task 7 (guide)");
    let sent: serde_json::Value = serde_json::from_str(&h.join().unwrap()).unwrap();
    assert_eq!(sent["op"], "run_task");
    assert_eq!(sent["text"], "open my inbox");
    assert_eq!(sent["mode"], "guide");
    assert_eq!(sent["token"], "secret");
}

#[test]
fn sends_a_named_saved_macro_without_changing_the_existing_wire() {
    let (dir, h) = fake_echo("{\"value\": {\"task_id\": 8}}\n");
    let out = agent(&dir.0).run_task("macro:morning").unwrap();
    assert_eq!(out, "Echo started task 8 (guide)");
    let sent: serde_json::Value = serde_json::from_str(&h.join().unwrap()).unwrap();
    assert_eq!(sent["op"], "run_task");
    assert_eq!(sent["text"], "macro:morning");
    assert_eq!(sent["macro"], "morning");
    assert_eq!(sent["mode"], "guide");
    assert_eq!(sent["token"], "secret");
}

#[test]
fn echo_errors_are_reported() {
    let (dir, h) = fake_echo("{\"error\": \"busy\"}\n");
    assert_eq!(
        agent(&dir.0).run_task("x").unwrap_err(),
        "Echo refused: busy"
    );
    h.join().unwrap();
    let (dir, h) = fake_echo("{\"error\": \"unauthorized\"}\n");
    assert!(agent(&dir.0)
        .run_task("x")
        .unwrap_err()
        .contains("not running"));
    h.join().unwrap();
}

#[test]
fn missing_echo_is_a_plain_failure() {
    let dir = tempdir::Dir::new();
    assert!(agent(&dir.0)
        .run_task("x")
        .unwrap_err()
        .contains("not running"));
}

#[test]
fn echo_overlays_are_never_moved() {
    let d = DenyList::default();
    assert!(d.denies(r"C:\Users\m\AppData\Local\Echo\app\Echo.exe"));
    assert!(d.denies("freefall-windows.exe"));
    assert!(!d.is_game(r"C:\Users\m\AppData\Local\Echo\app\Echo.exe"));
}
