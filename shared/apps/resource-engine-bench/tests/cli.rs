use std::path::PathBuf;
use std::process::Command;

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_resource-engine-bench"))
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/session.jsonl")
}

#[test]
fn replay_cli_prints_transitions_and_would_be_actions() {
    let output = binary()
        .arg("replay")
        .arg("--input")
        .arg(fixture_path())
        .output()
        .expect("run replay CLI");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Normal -> Gaming"));
    assert!(stdout.contains("Gaming -> Normal"));
    assert!(stdout.contains("Normal -> Pressure"));
    assert!(stdout.contains("Pressure -> Standby"));
    assert!(stdout.contains("Standby -> Normal"));
    assert!(stdout.contains("action=UnloadSpecialists"));
    assert!(stdout.contains("action=UnloadAll"));
    assert!(stdout.contains("replayed 12 samples; 6 transitions"));
}

#[test]
fn record_cli_rejects_unsafe_allocator_arguments_before_sensing() {
    let output = binary()
        .args([
            "record",
            "--output",
            "unused.jsonl",
            "--hold-memory-mib",
            "513",
            "--memory-cap-mib",
            "512",
        ])
        .output()
        .expect("run invalid record CLI");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot exceed"));

    let output = binary()
        .args([
            "record",
            "--output",
            "unused.jsonl",
            "--memory-cap-mib",
            "2049",
        ])
        .output()
        .expect("run excessive cap CLI");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("hard maximum"));
}
