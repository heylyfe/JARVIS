use lyfe_voice::audio::CancellationToken;
use lyfe_voice::core_contract::{
    Language, ProcessSpeechToText, SpeechToText, VoiceSession, WorkerProcessConfig,
};
use std::process::{Command, Output, Stdio};

fn worker(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_transcribe-worker"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn fails_with(args: &[&str], expected: &str) {
    let output = worker(args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{args:?} succeeded");
    assert!(output.stdout.is_empty(), "stdout is only for the protocol");
    assert!(stderr.contains(expected), "{args:?} gave {stderr:?}");
}

#[test]
fn missing_flags_and_files_stop_the_worker() {
    fails_with(&[], "--model is required");
    fails_with(
        &["--model", "missing-model.gguf", "--vad", "missing-vad.gguf"],
        "missing-vad.gguf",
    );
}

#[cfg(not(feature = "vulkan"))]
#[test]
fn vulkan_is_refused_instead_of_silently_using_the_cpu() {
    fails_with(
        &[
            "--model",
            "m.gguf",
            "--vad",
            "v.gguf",
            "--backend",
            "vulkan",
        ],
        "built without Vulkan",
    );
}

#[test]
fn the_app_is_told_why_the_worker_cannot_start() {
    let args = ["--model", "missing-model.gguf", "--vad", "missing-vad.gguf"];
    let config = WorkerProcessConfig::new(
        env!("CARGO_BIN_EXE_transcribe-worker"),
        args.map(String::from).to_vec(),
        std::time::Duration::from_secs(30),
    )
    .unwrap();
    let session = VoiceSession {
        session_id: 1,
        requested_language: Some(Language::French),
        streaming: false,
        wake_word_enabled: false,
        push_to_talk: true,
    };
    let error = ProcessSpeechToText::new(config)
        .start_session(session, &CancellationToken::new())
        .unwrap_err()
        .to_string();
    assert!(error.contains("missing-vad.gguf"), "got {error:?}");
}
