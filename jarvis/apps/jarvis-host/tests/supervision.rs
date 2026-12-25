#![cfg(unix)]

use jarvis_host::RestartingTtsProvider;
use lyfe_voice::contract::{Language, TtsRequest};
use lyfe_voice::tts::{ProcessTtsProvider, TtsProvider};
use lyfe_voice::{AudioData, CancellationToken};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn script(directory: &Path, name: &str, body: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, body).unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    use std::os::unix::fs::PermissionsExt;
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).unwrap();
    path
}

fn attempts(path: &Path) -> usize {
    fs::read_to_string(path).unwrap().trim().parse().unwrap()
}

#[test]
fn tts_worker_crash_restarts_in_a_new_process() {
    let directory = tempfile::tempdir().unwrap();
    let count = directory.path().join("attempts");
    let fixture = directory.path().join("fixture.wav");
    AudioData::mono(vec![0.0, 0.25, -0.25], 16_000)
        .write_wav(&fixture)
        .unwrap();
    let worker = script(
        directory.path(),
        "tts-worker.sh",
        r#"#!/bin/sh
count_file="$1"
fixture="$2"
output="$3"
count=0
if [ -f "$count_file" ]; then count=$(cat "$count_file"); fi
count=$((count + 1))
printf '%s' "$count" > "$count_file"
if [ "$count" -eq 1 ]; then
  exit 42
fi
cp "$fixture" "$output"
"#,
    );
    let inner = ProcessTtsProvider::new(
        "crash-test-tts",
        worker,
        vec![
            count.to_string_lossy().into_owned(),
            fixture.to_string_lossy().into_owned(),
            "{output}".to_string(),
        ],
        Duration::from_secs(2),
    )
    .unwrap();
    let provider = RestartingTtsProvider::new(inner);
    let audio = provider
        .synthesize(
            &TtsRequest::new(1, "test".to_string(), Language::English),
            &CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(audio.samples, vec![0.0, 0.25, -0.25]);
    assert_eq!(attempts(&count), 2);
}
