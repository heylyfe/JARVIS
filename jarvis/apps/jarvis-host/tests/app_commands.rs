use jarvis_core::adapters::mock::RecordingLauncher;
use jarvis_host::{FakeAudioInput, HostCoreAdapter, VoiceAppTable, VoiceHost};
use lyfe_voice::asr::MockAsrProvider;
use lyfe_voice::contract::{Language, Transcription, VoiceInputEvent, VOICE_CONTRACT_VERSION};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::io::NullAudioOutput;
use lyfe_voice::pipeline::PipelineConfig;
use lyfe_voice::tts::MockTtsProvider;
use lyfe_voice::wake_word::DisabledWakeWord;
use lyfe_voice::CancellationToken;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;

struct Fixture {
    _directory: TempDir,
    table: VoiceAppTable,
    notepad: PathBuf,
    snipping_tool: PathBuf,
    sketch: PathBuf,
    media: PathBuf,
    launcher: PathBuf,
    updates: PathBuf,
    review: PathBuf,
    decoy: PathBuf,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let system32 = directory.path().join("System32");
    let notepad = system32.join("notepad.exe");
    let snipping_tool = system32.join("SnippingTool.exe");
    let sketch = directory.path().join("Programs/LyfeOS/sketch/launch.exe");
    let media = directory.path().join("Programs/LyfeOS/media/launch.exe");
    let launcher = directory.path().join("Programs/LyfeOS/launcher/launch.exe");
    let updates = directory.path().join("Programs/LyfeOS/updates/launch.exe");
    let review = directory.path().join("Programs/LyfeOS/review/launch.exe");
    let decoy = system32.join("decoy.exe");
    for path in [
        &notepad,
        &snipping_tool,
        &sketch,
        &media,
        &launcher,
        &updates,
        &review,
        &decoy,
    ] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"fake executable").unwrap();
    }
    let table = VoiceAppTable::load(directory.path()).unwrap();
    Fixture {
        notepad: fs::canonicalize(notepad).unwrap(),
        snipping_tool: fs::canonicalize(snipping_tool).unwrap(),
        sketch: fs::canonicalize(sketch).unwrap(),
        media: fs::canonicalize(media).unwrap(),
        launcher: fs::canonicalize(launcher).unwrap(),
        updates: fs::canonicalize(updates).unwrap(),
        review: fs::canonicalize(review).unwrap(),
        decoy: fs::canonicalize(decoy).unwrap(),
        table,
        _directory: directory,
    }
}

fn adapter(fixture: &Fixture, launcher: &RecordingLauncher) -> HostCoreAdapter {
    HostCoreAdapter::with_app_launcher(fixture.table.clone(), Arc::new(launcher.clone())).unwrap()
}

fn final_transcription(adapter: &HostCoreAdapter, segment_id: u64, text: &str) -> CoreDirective {
    final_transcription_result(adapter, segment_id, text).unwrap()
}

#[test]
fn a_macro_that_cannot_play_is_answered_aloud() {
    let fixture = fixture();
    let adapter = adapter(&fixture, &RecordingLauncher::default());
    let CoreDirective::Speak(request) = final_transcription(&adapter, 1, "Play macro coffee.")
    else {
        panic!("expected a spoken reason");
    };
    assert!(request.text.contains("macros"), "{}", request.text);
    assert_eq!(adapter.pending_confirmation_id().unwrap(), None);
}

#[test]
fn spoken_app_command_launches_only_after_confirmation() {
    let fixture = fixture();
    let launcher = RecordingLauncher::default();
    let calls = launcher.calls();
    let adapter = adapter(&fixture, &launcher);

    let directive = final_transcription(&adapter, 1, "  OPEN   notepad ");
    let CoreDirective::Speak(request) = directive else {
        panic!("expected confirmation speech");
    };
    assert!(request.text.contains("Confirmation required"));
    assert!(calls.lock().unwrap().is_empty());
    assert!(adapter.pending_confirmation_id().unwrap().is_some());

    let directive = final_transcription(&adapter, 2, "confirm");
    assert!(matches!(directive, CoreDirective::Speak(_)));
    assert_eq!(*calls.lock().unwrap(), vec![fixture.notepad.clone()]);
    assert_eq!(adapter.pending_confirmation_id().unwrap(), None);
}

#[test]
fn fake_pipeline_screenshot_command_uses_typed_core_confirmation() {
    let fixture = fixture();
    let launcher = RecordingLauncher::default();
    let calls = launcher.calls();
    let input = Arc::new(FakeAudioInput::new(Vec::new(), Duration::ZERO));
    let host = VoiceHost::with_core(
        PipelineConfig::default(),
        input,
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        Arc::new(adapter(&fixture, &launcher)),
        Arc::new(MockTtsProvider::default()),
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();

    host.submit_text("take a screenshot", Language::English)
        .unwrap();
    assert!(calls.lock().unwrap().is_empty());
    let id = host.pending_confirmation_id().unwrap().unwrap();
    host.submit_text(&format!(":confirm {id}"), Language::English)
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), vec![fixture.snipping_tool.clone()]);
}

#[test]
fn installed_app_phrases_launch_only_after_confirmation() {
    let fixture = fixture();
    let launcher = RecordingLauncher::default();
    let calls = launcher.calls();
    let adapter = adapter(&fixture, &launcher);
    let cases = [
        ("open sketch", &fixture.sketch),
        ("launch sketch", &fixture.sketch),
        ("open media", &fixture.media),
        ("launch media", &fixture.media),
        ("play music", &fixture.media),
        ("open launcher", &fixture.launcher),
        ("launch launcher", &fixture.launcher),
        ("open updates", &fixture.updates),
        ("check for updates", &fixture.updates),
        ("open review", &fixture.review),
        ("review changes", &fixture.review),
    ];

    for (index, (phrase, expected)) in cases.into_iter().enumerate() {
        let segment_id = (index * 2 + 1) as u64;
        let directive = final_transcription(&adapter, segment_id, phrase);
        let CoreDirective::Speak(request) = directive else {
            panic!("expected confirmation speech for {phrase}");
        };
        assert!(request.text.contains("Confirmation required"));
        assert_eq!(calls.lock().unwrap().len(), index);
        final_transcription(&adapter, segment_id + 1, "confirm");
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), index + 1);
        assert_eq!(&recorded[index], expected);
    }
}

#[test]
fn fake_pipeline_play_music_uses_typed_core_confirmation() {
    let fixture = fixture();
    let launcher = RecordingLauncher::default();
    let calls = launcher.calls();
    let input = Arc::new(FakeAudioInput::new(Vec::new(), Duration::ZERO));
    let host = VoiceHost::with_core(
        PipelineConfig::default(),
        input,
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        Arc::new(adapter(&fixture, &launcher)),
        Arc::new(MockTtsProvider::default()),
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();

    host.submit_text("play music", Language::English).unwrap();
    assert!(calls.lock().unwrap().is_empty());
    let id = host.pending_confirmation_id().unwrap().unwrap();
    host.submit_text(&format!(":confirm {id}"), Language::English)
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), vec![fixture.media.clone()]);
}

#[test]
fn missing_apps_are_skipped() {
    let directory = tempfile::tempdir().unwrap();
    let system32 = directory.path().join("System32");
    fs::create_dir(&system32).unwrap();
    fs::write(system32.join("notepad.exe"), b"fake executable").unwrap();

    let table = VoiceAppTable::load(directory.path()).unwrap();
    assert_eq!(table.iter().count(), 1);
    assert!(table.resolve("take a screenshot").is_none());
    assert!(table.resolve("open sketch").is_none());
    assert!(table.resolve("play music").is_none());
    assert!(table.resolve("open launcher").is_none());
    assert!(table.resolve("check for updates").is_none());
}

#[test]
fn denial_wrong_id_and_unlisted_executable_never_launch() {
    let fixture = fixture();
    let launcher = RecordingLauncher::default();
    let calls = launcher.calls();
    let adapter = adapter(&fixture, &launcher);

    final_transcription(&adapter, 1, "open notepad");
    let wrong = final_transcription_result(&adapter, 2, ":confirm wrong-id");
    assert!(wrong.is_err());
    assert!(calls.lock().unwrap().is_empty());
    final_transcription(&adapter, 3, "deny");
    assert_eq!(adapter.pending_confirmation_id().unwrap(), None);

    let decoy = format!("open {}", fixture.decoy.display());
    assert!(final_transcription_result(&adapter, 4, &decoy).is_err());
    assert!(calls.lock().unwrap().is_empty());
}

fn final_transcription_result(
    adapter: &HostCoreAdapter,
    segment_id: u64,
    text: &str,
) -> lyfe_voice::VoiceResult<CoreDirective> {
    let mut transcription = Transcription::new(
        segment_id,
        text.to_string(),
        Language::English,
        "fake-pipeline".to_string(),
    );
    transcription.is_final = true;
    adapter.handle_event(
        &VoiceInputEvent::TranscriptionFinal {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            transcription,
        },
        &CancellationToken::new(),
    )
}
