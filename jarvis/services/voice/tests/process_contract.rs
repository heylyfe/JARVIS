use lyfe_voice::asr::{AsrProvider, ProcessAsrProvider};
use lyfe_voice::audio::CancellationToken;
use lyfe_voice::contract::{Language as SpeechLanguage, TtsRequest};
use lyfe_voice::core_contract::{
    AudioFrame, ContractError, ErrorCategory, Language, ProcessSpeechToText, ProcessTextToSpeech,
    SpeechEvent, SpeechRequest, SpeechToText, TextToSpeech, TranscriptionEvent, VoiceSession,
    WorkerProcessConfig,
};
use lyfe_voice::error::VoiceError;
use lyfe_voice::tts::{ProcessTtsProvider, TtsProvider};
use lyfe_voice::vad::{AudioSegment, SegmentEndReason};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn config(mode: &str, delay_ms: u64, timeout: Duration) -> WorkerProcessConfig {
    WorkerProcessConfig::new(
        PathBuf::from(env!("CARGO_BIN_EXE_voice-mock-worker")),
        vec![
            format!("--{mode}"),
            "--delay-ms".to_string(),
            delay_ms.to_string(),
        ],
        timeout,
    )
    .unwrap()
}

fn session() -> VoiceSession {
    VoiceSession {
        session_id: 7,
        requested_language: Some(Language::English),
        streaming: true,
        wake_word_enabled: false,
        push_to_talk: true,
    }
}

fn speech() -> SpeechRequest {
    SpeechRequest {
        utterance_id: 9,
        session_id: 7,
        text: "Hello from the canonical contract".to_string(),
        language: Language::English,
        voice_id: None,
        interruptible: true,
    }
}

fn tree_args(mode: &str, delay_ms: u64, pid_file: &Path, descendant: bool) -> Vec<String> {
    let mut args = Vec::new();
    if descendant {
        args.push("--descendant".to_string());
    } else {
        args.extend([
            format!("--{mode}"),
            "--delay-ms".to_string(),
            delay_ms.to_string(),
        ]);
    }
    args.extend([
        "--tree-depth".to_string(),
        "2".to_string(),
        "--pid-file".to_string(),
        pid_file.to_string_lossy().into_owned(),
    ]);
    args
}

fn tree_config(
    mode: &str,
    delay_ms: u64,
    timeout: Duration,
    pid_file: &Path,
) -> WorkerProcessConfig {
    WorkerProcessConfig::new(
        PathBuf::from(env!("CARGO_BIN_EXE_voice-mock-worker")),
        tree_args(mode, delay_ms, pid_file, false),
        timeout,
    )
    .unwrap()
}

fn wait_for_tree(base: &Path) -> Vec<u32> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut pids: Vec<u32> = fs::read_dir(base.parent().expect("PID parent"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path != base && path.extension().is_some_and(|ext| ext == "pid"))
            .filter_map(|path| {
                fs::read_to_string(path)
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
            })
            .collect();
        pids.sort_unstable();
        if pids.len() == 2 {
            return pids;
        }
        assert!(Instant::now() < deadline, "descendant PID files were not created");
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(target_os = "linux")]
fn linux_zombie(process_id: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{process_id}/stat")) else {
        return false;
    };
    stat.rsplit_once(") ")
        .and_then(|(_, rest)| rest.as_bytes().first())
        .is_some_and(|state| *state == b'Z')
}

#[cfg(unix)]
fn process_exists(process_id: u32) -> bool {
    #[cfg(target_os = "linux")]
    if linux_zombie(process_id) {
        return false;
    }
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    if unsafe { kill(process_id as i32, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(3)
}

#[cfg(windows)]
fn process_exists(process_id: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process.is_null() {
        return std::io::Error::last_os_error().raw_os_error()
            != Some(ERROR_INVALID_PARAMETER as i32);
    }
    let mut exit_code = 0_u32;
    let queried = unsafe { GetExitCodeProcess(process, &mut exit_code) };
    unsafe {
        CloseHandle(process);
    }
    queried == 0 || exit_code == STILL_ACTIVE as u32
}

fn assert_tree_terminated(pids: &[u32]) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if pids.iter().all(|pid| !process_exists(*pid)) {
            return;
        }
        assert!(Instant::now() < deadline, "descendants still running: {pids:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn test_segment() -> AudioSegment {
    AudioSegment {
        id: 3,
        samples: vec![0.0; 160],
        sample_rate: 16_000,
        start_sample: 0,
        end_sample: 160,
        reason: SegmentEndReason::EndOfStream,
    }
}

#[test]
fn asr_worker_round_trip_uses_canonical_events_and_busy_errors() {
    let mut client = ProcessSpeechToText::new(config("asr", 0, Duration::from_secs(2)));
    let cancel = CancellationToken::new();
    client.start_session(session(), &cancel).unwrap();
    let busy = client.start_session(session(), &cancel).unwrap_err();
    assert!(matches!(busy, VoiceError::QueueFull));
    assert_eq!(
        ContractError::from_voice(7, None, &busy).category,
        ErrorCategory::Busy
    );

    let samples = vec![8_192_i16; 160];
    let mut events = Vec::new();
    for sequence in 1..=100 {
        let frame = AudioFrame {
            session_id: 7,
            sequence,
            timestamp_ms: sequence * 10,
            sample_rate_hz: 16_000,
            channels: 1,
            samples: &samples,
        };
        events.extend(client.push_audio(frame, &cancel).unwrap());
    }
    events.extend(client.finish_session(7, &cancel).unwrap());
    let final_event = events
        .iter()
        .find(|event| matches!(event, TranscriptionEvent::Final(_)))
        .expect("final transcript");
    let TranscriptionEvent::Final(transcript) = final_event else {
        unreachable!()
    };
    assert_eq!(transcript.text, "hello from worker");
    assert_eq!(transcript.language, Language::English);
    assert_eq!(transcript.session_id, 7);
}

#[test]
fn tts_worker_flushes_first_audio_before_later_chunks() {
    let mut client = ProcessTextToSpeech::new(config("tts", 0, Duration::from_secs(2)));
    let started = Instant::now();
    let mut first_audio = None;
    let mut sequences = Vec::new();
    client
        .speak(speech(), &CancellationToken::new(), &mut |event| {
            if let SpeechEvent::AudioChunk { sequence, .. } = event {
                if first_audio.is_none() {
                    first_audio = Some(Instant::now());
                }
                sequences.push(sequence);
            }
        })
        .unwrap();
    let completed = Instant::now();
    let first_audio = first_audio.expect("first audio chunk");
    assert!(completed.duration_since(first_audio) >= Duration::from_millis(300));
    assert_eq!(sequences, vec![0, 1, 2]);
    assert!(started.elapsed() >= Duration::from_millis(400));
}

#[test]
fn tts_worker_deadline_maps_to_timeout() {
    let mut client = ProcessTextToSpeech::new(config("tts", 500, Duration::from_millis(50)));
    let error = client
        .speak(speech(), &CancellationToken::new(), &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, VoiceError::Timeout(_)));
    assert_eq!(
        ContractError::from_voice(7, None, &error).category,
        ErrorCategory::Timeout
    );
}

#[test]
fn tts_worker_active_cancellation_kills_the_worker() {
    let mut client = ProcessTextToSpeech::new(config("tts", 500, Duration::from_secs(2)));
    let cancel = CancellationToken::new();
    let cancelled = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        cancelled.cancel();
    });
    let started = Instant::now();
    let error = client.speak(speech(), &cancel, &mut |_| {}).unwrap_err();
    assert!(matches!(error, VoiceError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        ContractError::from_voice(7, None, &error).category,
        ErrorCategory::Cancelled
    );
}

#[test]
fn external_core_style_cancellation_reaches_process_client() {
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let external = Arc::clone(&flag);
    let cancel = CancellationToken::from_check(move || {
        external.load(std::sync::atomic::Ordering::Acquire)
    });
    let mut client = ProcessTextToSpeech::new(config("tts", 0, Duration::from_secs(2)));
    assert!(matches!(
        client.speak(speech(), &cancel, &mut |_| {}),
        Err(VoiceError::Cancelled)
    ));
}

#[test]
fn canonical_cancellation_kills_the_descendant_tree() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("tree.pid");
    let worker_base = base.clone();
    let cancel = CancellationToken::new();
    let worker_cancel = cancel.clone();
    let handle = thread::spawn(move || {
        let mut client = ProcessTextToSpeech::new(tree_config(
            "tts",
            5_000,
            Duration::from_secs(10),
            &worker_base,
        ));
        client.speak(speech(), &worker_cancel, &mut |_| {})
    });
    let pids = wait_for_tree(&base);
    cancel.cancel();
    let error = handle.join().unwrap().unwrap_err();
    assert!(matches!(error, VoiceError::Cancelled));
    assert_tree_terminated(&pids);
}

#[test]
fn canonical_timeout_kills_the_descendant_tree() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("tree.pid");
    let worker_base = base.clone();
    let handle = thread::spawn(move || {
        let mut client = ProcessTextToSpeech::new(tree_config(
            "tts",
            5_000,
            Duration::from_secs(2),
            &worker_base,
        ));
        client.speak(speech(), &CancellationToken::new(), &mut |_| {})
    });
    let pids = wait_for_tree(&base);
    let error = handle.join().unwrap().unwrap_err();
    assert!(matches!(error, VoiceError::Timeout(_)));
    assert_tree_terminated(&pids);
}

#[test]
fn canonical_connection_drop_kills_the_descendant_tree() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("tree.pid");
    let mut client = ProcessSpeechToText::new(tree_config(
        "asr",
        0,
        Duration::from_secs(2),
        &base,
    ));
    client
        .start_session(session(), &CancellationToken::new())
        .unwrap();
    let pids = wait_for_tree(&base);
    drop(client);
    assert_tree_terminated(&pids);
}

#[test]
fn legacy_asr_cancellation_kills_the_descendant_tree() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("tree.pid");
    let mut args = tree_args("", 0, &base, true);
    args.extend(["--input".to_string(), "{audio}".to_string()]);
    let provider = ProcessAsrProvider::new(
        "tree-test",
        PathBuf::from(env!("CARGO_BIN_EXE_voice-mock-worker")),
        args,
        Duration::from_secs(10),
    )
    .unwrap();
    let cancel = CancellationToken::new();
    let worker_cancel = cancel.clone();
    let handle = thread::spawn(move || {
        provider.transcribe(
            &test_segment(),
            SpeechLanguage::English,
            &worker_cancel,
            &mut |_| {},
        )
    });
    let pids = wait_for_tree(&base);
    cancel.cancel();
    let error = handle.join().unwrap().unwrap_err();
    assert!(matches!(error, VoiceError::Cancelled));
    assert_tree_terminated(&pids);
}

#[test]
fn legacy_tts_timeout_kills_the_descendant_tree() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("tree.pid");
    let mut args = tree_args("", 0, &base, true);
    args.extend(["--output".to_string(), "{output}".to_string()]);
    let provider = ProcessTtsProvider::new(
        "tree-test",
        PathBuf::from(env!("CARGO_BIN_EXE_voice-mock-worker")),
        args,
        Duration::from_secs(2),
    )
    .unwrap();
    let handle = thread::spawn(move || {
        provider.synthesize(
            &TtsRequest::new(9, "tree test".to_string(), SpeechLanguage::English),
            &CancellationToken::new(),
        )
    });
    let pids = wait_for_tree(&base);
    let error = handle.join().unwrap().unwrap_err();
    assert!(matches!(error, VoiceError::Timeout(_)));
    assert_tree_terminated(&pids);
}

#[test]
fn legacy_process_exit_kills_the_descendant_tree() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("tree.pid");
    let mut args = tree_args("asr", 0, &base, false);
    args.extend([
        "--startup-delay-ms".to_string(),
        "250".to_string(),
        "--input".to_string(),
        "{audio}".to_string(),
    ]);
    let provider = ProcessAsrProvider::new(
        "tree-test",
        PathBuf::from(env!("CARGO_BIN_EXE_voice-mock-worker")),
        args,
        Duration::from_secs(2),
    )
    .unwrap();
    let _ = provider.transcribe(
        &test_segment(),
        SpeechLanguage::English,
        &CancellationToken::new(),
        &mut |_| {},
    );
    let pids = wait_for_tree(&base);
    assert_tree_terminated(&pids);
}
