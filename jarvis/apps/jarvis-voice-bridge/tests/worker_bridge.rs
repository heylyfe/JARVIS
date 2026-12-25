//! Cross-process tests: Core <-> bridge <-> GPL-free test worker processes.

use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use jarvis_core::{
    model::mock::ScriptedProvider,
    voice::{SpeechRequest, SpeechToText, TextToSpeech, VoiceSession},
    CancelToken, CoreError, JarvisCore, Language, ModelRole, ModelSpec, RouteSource,
};
use jarvis_voice_bridge::{
    contract_error_from_core, core_error_from_contract, run_voice_turn, VoiceTurnRequest,
    WorkerSpeechToText, WorkerTextToSpeech,
};
use lyfe_voice::core_contract::WorkerProcessConfig;

fn worker(mode: &str, delay_ms: u64, timeout: Duration) -> WorkerProcessConfig {
    WorkerProcessConfig::new(
        PathBuf::from(env!("CARGO_BIN_EXE_jarvis-voice-test-worker")),
        vec![
            format!("--{mode}"),
            "--delay-ms".to_string(),
            delay_ms.to_string(),
        ],
        timeout,
    )
    .unwrap()
}

fn scripted_core(reply: &str) -> JarvisCore {
    let (provider, _) = ScriptedProvider::new(vec![format!(
        "{{\"type\":\"response\",\"text\":{}}}",
        serde_json::to_string(reply).unwrap()
    )]);
    let mut builder = JarvisCore::builder();
    builder
        .register_model(
            ModelSpec {
                id: "scripted".to_string(),
                role: ModelRole::Core,
                estimated_resident_bytes: 1024 * 1024,
                estimated_dedicated_vram_bytes: 0,
                estimated_shared_vram_bytes: 0,
                context_tokens: 2048,
            },
            Box::new(provider),
        )
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    builder.build().unwrap()
}

fn session(id: u64) -> VoiceSession {
    VoiceSession {
        session_id: id,
        requested_language: Some(Language::English),
        streaming: true,
        wake_word_enabled: false,
        push_to_talk: true,
    }
}

fn speech(text: &str) -> SpeechRequest {
    SpeechRequest {
        utterance_id: 9,
        session_id: 7,
        text: text.to_string(),
        language: Language::English,
        voice_id: None,
        interruptible: true,
    }
}

#[test]
fn spoken_turn_flows_through_worker_processes_and_core() {
    let mut core = scripted_core("Hello, I am listening.");
    let mut stt = WorkerSpeechToText::new(worker("asr", 0, Duration::from_secs(5)));
    let mut tts = WorkerTextToSpeech::new(worker("tts", 0, Duration::from_secs(5)));
    let pcm = vec![8_192_i16; 16_000];
    let turn = run_voice_turn(
        &mut core,
        &mut stt,
        &mut tts,
        &VoiceTurnRequest {
            session_id: 7,
            utterance_id: 9,
            requested_language: Some(Language::English),
            frame_samples: 160,
        },
        &pcm,
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(turn.transcript.text, "hello from worker");
    assert!(turn.transcript.is_final);
    assert_eq!(turn.transcript.language, Language::English);
    assert_eq!(turn.turn.route, RouteSource::Model);
    assert_eq!(turn.turn.response, "Hello, I am listening.");
    assert_eq!(turn.speech_language, Language::English);
    assert!(turn.speech_chunks >= 2, "{}", turn.speech_chunks);
    assert!(turn.speech_finished);
    assert_eq!(turn.speech_sample_rate_hz, Some(16_000));
    assert_eq!(turn.speech_pcm.len(), 8_000);
}

#[test]
fn second_session_with_same_id_is_core_busy_and_round_trips() {
    let mut stt = WorkerSpeechToText::new(worker("asr", 0, Duration::from_secs(5)));
    let cancel = CancelToken::new();
    stt.start_session(session(7), &cancel).unwrap();
    let busy = stt.start_session(session(7), &cancel).unwrap_err();
    assert!(matches!(busy, CoreError::Busy(_)), "{busy:?}");
    assert_eq!(busy.category(), "busy");
    let contract = contract_error_from_core(7, None, &busy);
    assert_eq!(core_error_from_contract(contract).category(), "busy");
    stt.cancel_session(7).unwrap();
}

#[test]
fn worker_deadline_is_core_timeout_and_round_trips() {
    let mut tts = WorkerTextToSpeech::new(worker("tts", 1_000, Duration::from_millis(200)));
    let started = Instant::now();
    let error = tts
        .speak(speech("slow"), &CancelToken::new(), &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, CoreError::Timeout(_)), "{error:?}");
    assert!(started.elapsed() < Duration::from_millis(900));
    let contract = contract_error_from_core(7, None, &error);
    assert_eq!(core_error_from_contract(contract), error);
}

#[test]
fn core_token_cancels_active_tts_worker() {
    let mut tts = WorkerTextToSpeech::new(worker("tts", 0, Duration::from_secs(5)));
    let cancel = CancelToken::new();
    let remote = cancel.clone();
    let mut chunks = 0;
    let started = Instant::now();
    let error = tts
        .speak(speech("interrupt me"), &cancel, &mut |event| {
            if matches!(event, jarvis_core::voice::SpeechEvent::AudioChunk { .. }) {
                chunks += 1;
                let remote = remote.clone();
                thread::spawn(move || remote.cancel());
            }
        })
        .unwrap_err();
    assert_eq!(error, CoreError::Cancelled);
    assert_eq!(chunks, 1, "second chunk (400 ms later) must not arrive");
    assert!(started.elapsed() < Duration::from_millis(400));
}

#[test]
fn cancelled_core_token_stops_turn_before_any_worker_starts() {
    let mut core = scripted_core("unused");
    let mut stt = WorkerSpeechToText::new(worker("asr", 0, Duration::from_secs(5)));
    let mut tts = WorkerTextToSpeech::new(worker("tts", 0, Duration::from_secs(5)));
    let cancel = CancelToken::new();
    cancel.cancel();
    let error = run_voice_turn(
        &mut core,
        &mut stt,
        &mut tts,
        &VoiceTurnRequest::default(),
        &[1_i16; 1_600],
        &cancel,
    )
    .unwrap_err();
    assert_eq!(error, CoreError::Cancelled);
}
