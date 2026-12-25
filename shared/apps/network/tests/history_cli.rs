use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "network-history-cli-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("history.tsv")
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_network-history"))
        .args(arguments)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn demo_is_create_new_and_query_reports_every_state() {
    let directory = TestDirectory::new();
    let path = directory.file();
    let path = path.to_str().unwrap();

    let demo = run(&["--demo", path]);
    assert!(demo.status.success(), "{}", stderr(&demo));
    assert!(stdout(&demo).contains("retained=4"));
    assert!(directory.file().exists());

    let duplicate = run(&["--demo", path]);
    assert!(!duplicate.status.success());
    assert!(stderr(&duplicate).contains("refusing to overwrite"));

    for (at, state, sequence) in [
        ("2026-01-01T00:00:30Z", "good", 1),
        ("2026-01-01T00:01:30Z", "unstable", 2),
    ] {
        let output = run(&["--file", path, "--at", at]);
        assert!(output.status.success(), "{}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains(&format!("connection health was {state}")));
        assert!(text.contains(&format!("sequence={sequence}")));
    }

    let bad = run(&["--file", path, "--at", "2026-01-01T00:02:30Z"]);
    assert!(bad.status.success(), "{}", stderr(&bad));
    let bad_stdout = stdout(&bad);
    assert!(bad_stdout.contains("connection health was bad"));
    assert!(bad_stdout.contains("synthetic bad evidence"));
    assert!(bad_stdout.contains("sequence=3"));

    let unknown = run(&["--file", path, "--at", "2026-01-01T00:10:00Z"]);
    assert!(unknown.status.success(), "{}", stderr(&unknown));
    assert!(stdout(&unknown).contains("connection health was unknown"));

    let before_first = run(&["--file", path, "--at", "2025-12-31T23:59:59Z"]);
    assert!(before_first.status.success());
    assert!(stdout(&before_first).contains("connection health was unknown"));
}

#[test]
fn query_rejects_bad_input_without_creating_or_changing_a_file() {
    let directory = TestDirectory::new();
    let path = directory.file();
    let path_text = path.to_str().unwrap();

    let invalid_time = run(&["--file", path_text, "--at", "yesterday"]);
    assert!(!invalid_time.status.success());
    assert!(stderr(&invalid_time).contains("invalid --at timestamp"));
    assert!(!path.exists());

    let missing = run(&["--file", path_text, "--at", "2026-01-01T00:00:00Z"]);
    assert!(!missing.status.success());
    assert!(stderr(&missing).contains("failed to load history"));
    assert!(!path.exists());

    fs::write(&path, "corrupt").unwrap();
    let corrupt = run(&["--file", path_text, "--at", "2026-01-01T00:00:00Z"]);
    assert!(!corrupt.status.success());
    assert!(stderr(&corrupt).contains("failed to load history"));
    assert_eq!(fs::read(&path).unwrap(), b"corrupt");
}
