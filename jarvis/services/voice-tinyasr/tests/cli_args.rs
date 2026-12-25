//! Model-free checks of the worker's command line. They run in CI, where no
//! TinyASR model or speech audio is available, so the crate always has at
//! least one test that exercises the real binary.

use std::process::{Command, Output};

fn worker(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tinyasr-worker"))
        .args(args)
        .output()
        .expect("tinyasr-worker starts")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn refuses_to_start_without_model_and_vad() {
    let output = worker(&[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("--model, --vad"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn rejects_unknown_arguments() {
    let output = worker(&["--definitely-not-a-flag"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("unknown argument"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn rejects_invalid_values() {
    for args in [
        &["--decode-mode", "fast"][..],
        &["--language", "de"][..],
        &["--low-cpu", "maybe"][..],
        &["--decode-rtf", "0"][..],
        &["--threads", "many"][..],
    ] {
        let output = worker(args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(
            stderr(&output).starts_with("tinyasr-worker: "),
            "{args:?}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn one_shot_requires_input_and_language() {
    let output = worker(&["--model", "m.bin", "--vad", "v.bin", "--one-shot"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("one-shot mode requires"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn missing_model_file_is_an_error_not_a_panic() {
    let dir = std::env::temp_dir().join(format!("tinyasr-cli-{}", std::process::id()));
    let model = dir.join("missing-model.bin");
    let vad = dir.join("missing-vad.bin");
    let output = worker(&[
        "--model",
        model.to_str().unwrap(),
        "--vad",
        vad.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).starts_with("tinyasr-worker: "),
        "{}",
        stderr(&output)
    );
}
