mod common;

use std::sync::Arc;

use common::{policy, TestDir};

use jarvis_core::{
    adapters::{
        mock::{MockMonitorPort, MockSearchPort, RecordingLauncher},
        SearchResult,
    },
    context::ConversationContext,
    tools::ToolAdapters,
    voice::{
        validate_audio_frame, AudioFrame, SpeechEvent, SpeechRequest, TextToSpeech,
        TranscriptionResult, VoiceSession,
    },
    CancelToken, CoreError, InputProcessor, JarvisCore, Language, Result, RouteSource, TurnStatus,
};

fn transcript(text: &str, language: Language, is_final: bool) -> TranscriptionResult {
    TranscriptionResult {
        session_id: 7,
        segment_id: 11,
        text: text.to_string(),
        language,
        language_confidence: Some(0.95),
        is_final,
        start_ms: 100,
        end_ms: 200,
    }
}

#[derive(Default)]
struct MockTts {
    requests: Vec<SpeechRequest>,
}

impl TextToSpeech for MockTts {
    fn speak(
        &mut self,
        request: SpeechRequest,
        cancel: &CancelToken,
        sink: &mut dyn FnMut(SpeechEvent),
    ) -> Result<()> {
        cancel.check()?;
        sink(SpeechEvent::Started {
            utterance_id: request.utterance_id,
        });
        self.requests.push(request.clone());
        sink(SpeechEvent::Finished {
            utterance_id: request.utterance_id,
        });
        Ok(())
    }

    fn cancel_speech(&mut self, _utterance_id: u64) -> Result<()> {
        Ok(())
    }
}

#[test]
fn final_french_transcript_reaches_core_and_mock_tts() {
    let adapters = ToolAdapters::new(
        Arc::new(MockSearchPort::new(vec![SearchResult {
            id: "synthetic:report".to_string(),
            title: "Synthetic report".to_string(),
            subtitle: "Fixture".to_string(),
            path: None,
            synthetic: true,
        }])),
        Arc::new(MockMonitorPort),
        Arc::new(RecordingLauncher::default()),
    );
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();
    let turn = core
        .handle_transcription(
            &transcript("recherche report", Language::French, true),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(turn.route, RouteSource::Deterministic);
    assert_eq!(turn.language, Language::French);
    assert!(turn.execution.is_some());

    let mut tts = MockTts::default();
    let mut events = Vec::new();
    tts.speak(
        SpeechRequest {
            utterance_id: 1,
            session_id: 7,
            text: turn.response,
            language: Language::French,
            voice_id: None,
            interruptible: true,
        },
        &CancelToken::new(),
        &mut |event| events.push(event),
    )
    .unwrap();
    assert_eq!(tts.requests.len(), 1);
    assert_eq!(events.len(), 2);
}

#[test]
fn final_voice_yes_and_no_control_pending_file_changes() {
    let root = TestDir::new("voice-confirmation");
    let approved = root.path().join("approved");
    let denied = root.path().join("denied");
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), true, false))
        .build()
        .unwrap();

    let pending = core
        .handle_transcription(
            &transcript(
                &format!("create folder {}", approved.display()),
                Language::English,
                true,
            ),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(!approved.exists());
    assert!(matches!(
        core.handle_transcription(
            &transcript("yes", Language::English, false),
            &CancelToken::new()
        ),
        Err(CoreError::InvalidInput(_))
    ));
    assert!(!approved.exists());
    let confirmed = core
        .handle_transcription(
            &transcript("yes", Language::English, true),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(confirmed.status, TurnStatus::Completed);
    assert!(approved.is_dir());

    let pending = core
        .handle_text(
            &format!("create folder {}", denied.display()),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    let refused = core
        .handle_transcription(
            &transcript("non", Language::French, true),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(refused.status, TurnStatus::Refused);
    assert!(!denied.exists());
}

#[test]
fn partial_unknown_and_invalid_transcripts_are_rejected_without_side_effects() {
    let search = MockSearchPort::new(vec![SearchResult {
        id: "synthetic:report".to_string(),
        title: "Synthetic report".to_string(),
        subtitle: "Fixture".to_string(),
        path: None,
        synthetic: true,
    }]);
    let search_calls = search.calls();
    let launcher = RecordingLauncher::default();
    let launch_calls = launcher.calls();
    let adapters = ToolAdapters::new(
        Arc::new(search),
        Arc::new(MockMonitorPort),
        Arc::new(launcher),
    );
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();
    assert!(matches!(
        core.handle_transcription(
            &transcript("find report", Language::English, false),
            &CancelToken::new()
        ),
        Err(CoreError::InvalidInput(_))
    ));
    assert!(matches!(
        core.handle_transcription(
            &transcript("find report", Language::Unknown, true),
            &CancelToken::new()
        ),
        Err(CoreError::LanguageRequired)
    ));
    let mut bad_confidence = transcript("find report", Language::English, true);
    bad_confidence.language_confidence = Some(1.5);
    assert!(matches!(
        core.handle_transcription(&bad_confidence, &CancelToken::new()),
        Err(CoreError::InvalidInput(_))
    ));
    let mut bad_times = transcript("find report", Language::English, true);
    bad_times.start_ms = 300;
    bad_times.end_ms = 200;
    assert!(matches!(
        core.handle_transcription(&bad_times, &CancelToken::new()),
        Err(CoreError::InvalidInput(_))
    ));
    assert!(search_calls.lock().unwrap().is_empty());
    assert!(launch_calls.lock().unwrap().is_empty());
    assert!(core.context().is_empty());
    assert_eq!(core.status().audit_events, 0);
}

#[test]
fn voice_session_language_json_rejects_auto() {
    for (encoded, expected) in [
        ("unknown", Language::Unknown),
        ("en", Language::English),
        ("fr", Language::French),
    ] {
        let json = format!(
            "{{\"session_id\":7,\"requested_language\":\"{encoded}\",\"streaming\":true,\"wake_word_enabled\":false,\"push_to_talk\":true}}"
        );
        let session: VoiceSession = serde_json::from_str(&json).unwrap();
        assert_eq!(session.requested_language, Some(expected));
        assert_eq!(
            serde_json::from_str::<VoiceSession>(&serde_json::to_string(&session).unwrap())
                .unwrap()
                .requested_language,
            Some(expected)
        );
    }
    let auto = "{\"session_id\":7,\"requested_language\":\"auto\",\"streaming\":true,\"wake_word_enabled\":false,\"push_to_talk\":true}";
    assert!(serde_json::from_str::<VoiceSession>(auto).is_err());
}

#[test]
fn audio_frames_are_bounded_and_validated() {
    let samples = [0i16; 160];
    let frame = AudioFrame {
        session_id: 1,
        sequence: 1,
        timestamp_ms: 0,
        sample_rate_hz: 16_000,
        channels: 1,
        samples: &samples,
    };
    assert!(validate_audio_frame(&frame).is_ok());
    let invalid = AudioFrame {
        samples: &[],
        ..frame
    };
    assert!(validate_audio_frame(&invalid).is_err());
}

#[test]
fn conversation_context_enforces_message_and_byte_bounds() {
    let mut context = ConversationContext::default();
    for _ in 0..300 {
        context.push_user("x".repeat(100), Language::English);
    }
    assert!(context.len() <= 256);
    assert!(context.len() >= 128, "the message cap drops in one block");
    assert!(context.bytes() <= 32 * 1024);
    let recent = context.recent(250);
    assert!(recent.len() <= 2);
    assert!(
        recent
            .iter()
            .map(|message| message.text.len())
            .sum::<usize>()
            <= 250
    );
    context.clear();
    assert!(context.is_empty());
    assert_eq!(context.bytes(), 0);
}

#[test]
fn input_processor_rejects_controls_and_oversized_text() {
    let processor = InputProcessor::default();
    assert!(processor.process("hello\0world").is_err());
    assert!(processor.process(&"x".repeat(5000)).is_err());
    assert_eq!(
        processor.process("  bonjour   monde  ").unwrap().text,
        "bonjour   monde"
    );
    assert_eq!(
        processor.process("bonjour monde").unwrap().language,
        Language::French
    );
}
