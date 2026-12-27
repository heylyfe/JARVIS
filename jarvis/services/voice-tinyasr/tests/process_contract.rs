use lyfe_voice::audio::{AudioData, CancellationToken};
use lyfe_voice::core_contract::{
    AudioFrame, Language, ProcessSpeechToText, SpeechToText, TranscriptionEvent, VoiceSession,
    WorkerProcessConfig,
};
use std::path::PathBuf;
use std::time::Duration;

#[test]
#[ignore = "requires explicitly supplied pinned TinyASR models and speech audio"]
fn real_tinyasr_worker_round_trip_with_explicit_assets() {
    let model = std::env::var("TINYASR_TEST_MODEL").expect("TINYASR_TEST_MODEL");
    let vad = std::env::var("TINYASR_TEST_VAD").expect("TINYASR_TEST_VAD");
    let input = std::env::var("TINYASR_TEST_INPUT").expect("TINYASR_TEST_INPUT");
    let config = WorkerProcessConfig::new(
        PathBuf::from(env!("CARGO_BIN_EXE_tinyasr-worker")),
        vec![
            "--model".to_string(),
            model,
            "--vad".to_string(),
            vad,
            "--decode-mode".to_string(),
            "finished_recording".to_string(),
        ],
        Duration::from_secs(120),
    )
    .unwrap();
    let mut client = ProcessSpeechToText::new(config);
    let cancel = CancellationToken::new();
    client
        .start_session(
            VoiceSession {
                session_id: 7,
                requested_language: Some(Language::English),
                streaming: false,
                wake_word_enabled: false,
                push_to_talk: false,
            },
            &cancel,
        )
        .unwrap();
    let audio = AudioData::read(input).unwrap().resampled(16_000).unwrap();
    let samples: Vec<i16> = audio
        .to_mono()
        .iter()
        .map(|sample| (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16)
        .collect();
    let mut events = Vec::new();
    for (index, chunk) in samples.chunks(160).enumerate() {
        let sequence = index as u64 + 1;
        events.extend(
            client
                .push_audio(
                    AudioFrame {
                        session_id: 7,
                        sequence,
                        timestamp_ms: sequence * 10,
                        sample_rate_hz: 16_000,
                        channels: 1,
                        samples: chunk,
                    },
                    &cancel,
                )
                .unwrap(),
        );
    }
    events.extend(client.finish_session(7, &cancel).unwrap());
    assert!(events.iter().any(|event| matches!(
        event,
        TranscriptionEvent::Final(transcript) if !transcript.text.trim().is_empty()
    )));
}

/// A short question that starts at the first sample must not come back empty.
/// Runs with the pinned TinyASR model:
/// TINYASR_TEST_MODEL=... TINYASR_TEST_VAD=... \
///   cargo test --manifest-path jarvis/services/voice-tinyasr/Cargo.toml \
///   --test process_contract -- --ignored
#[test]
#[ignore = "requires explicitly supplied pinned TinyASR model and VAD"]
fn short_question_that_starts_at_once_is_heard() {
    let model = std::env::var("TINYASR_TEST_MODEL").expect("TINYASR_TEST_MODEL");
    let vad = std::env::var("TINYASR_TEST_VAD").expect("TINYASR_TEST_VAD");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/moon-question.wav");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tinyasr-worker"))
        .args([
            "--model",
            &model,
            "--vad",
            &vad,
            "--decode-mode",
            "finished_recording",
            "--one-shot",
            "--input",
            fixture.to_str().unwrap(),
            "--language",
            "en",
        ])
        .output()
        .expect("tinyasr-worker starts");
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.trim();
    assert!(
        output.status.success() && !text.is_empty(),
        "moon question was not heard: stdout={text:?} stderr={:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.to_ascii_lowercase().contains("moon"),
        "moon question transcript has no moon: {text:?}"
    );
}

/// The full-context pass can return no words at all for this clip. The
/// finished-recording mode must retry with the streaming pass instead of
/// failing with an empty final transcript.
/// TINYASR_TEST_MODEL=... TINYASR_TEST_VAD=... \
///   cargo test --manifest-path jarvis/services/voice-tinyasr/Cargo.toml \
///   --test process_contract -- --ignored
#[test]
#[ignore = "requires explicitly supplied pinned TinyASR model and VAD"]
fn empty_finished_pass_falls_back_to_streaming() {
    let model = std::env::var("TINYASR_TEST_MODEL").expect("TINYASR_TEST_MODEL");
    let vad = std::env::var("TINYASR_TEST_VAD").expect("TINYASR_TEST_VAD");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/moon-question-16k.wav");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tinyasr-worker"))
        .args([
            "--model",
            &model,
            "--vad",
            &vad,
            "--decode-mode",
            "finished_recording",
            "--one-shot",
            "--input",
            fixture.to_str().unwrap(),
            "--language",
            "en",
            "--threads",
            "2",
            "--beam",
            "4",
        ])
        .output()
        .expect("tinyasr-worker starts");
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.trim();
    assert!(
        output.status.success() && !text.is_empty(),
        "16 kHz moon question was not heard: stdout={text:?} stderr={:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.to_ascii_lowercase().contains("moon"),
        "16 kHz moon question transcript has no moon: {text:?}"
    );
}
