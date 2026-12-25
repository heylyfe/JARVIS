use std::process::Command;

fn host() -> Command {
    Command::new(env!("CARGO_BIN_EXE_jarvis-host"))
}

#[test]
fn no_arguments_is_off_and_starts_nothing() {
    let output = host().output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("off by default"));
    assert!(stdout.contains("no audio or workers were started"));
    assert!(stdout.contains("--vault-root DIR"));
}

#[test]
fn run_without_enabled_is_off_even_without_worker_paths() {
    let output = host().arg("run").output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("jarvis-host is off"));
}

#[test]
fn enabled_run_validates_workers_before_opening_audio() {
    let output = host().args(["run", "--enabled"]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--tinyasr-worker"));
    assert!(stderr.contains("--espeak-worker"));
}

#[test]
fn enabled_run_rejects_missing_files_before_opening_audio() {
    let output = host()
        .args([
            "run",
            "--enabled",
            "--tinyasr-worker",
            "/missing/tinyasr-worker",
            "--tinyasr-model",
            "/missing/model.bin",
            "--tinyasr-vad",
            "/missing/vad.bin",
            "--espeak-worker",
            "/missing/espeak-worker",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not a file"));
}

#[test]
fn help_does_not_start_mic_test() {
    let output = host().args(["mic-test", "--help"]).output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("off by default"));
    assert!(!stdout.contains("mic-test: scripted fake audio"));
}
