use jarvis_core::adapters::mock::RecordingLauncher;
use jarvis_host::{
    FakeAudioInput, HostCoreAdapter, NoteVault, VoiceAppTable, VoiceHost, MAX_NOTE_CHARS,
};
use lyfe_voice::asr::MockAsrProvider;
use lyfe_voice::contract::{
    Language, Transcription, TtsRequest, VoiceInputEvent, VOICE_CONTRACT_VERSION,
};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::io::NullAudioOutput;
use lyfe_voice::pipeline::PipelineConfig;
use lyfe_voice::tts::{TtsCapabilities, TtsProvider};
use lyfe_voice::wake_word::DisabledWakeWord;
use lyfe_voice::{AudioData, CancellationToken};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use tempfile::TempDir;

struct Fixture {
    _directory: TempDir,
    vault: PathBuf,
    note: PathBuf,
}

struct RecordingTts {
    sender: mpsc::Sender<String>,
}

impl RecordingTts {
    fn channel() -> (Self, mpsc::Receiver<String>) {
        let (sender, receiver) = mpsc::channel();
        (Self { sender }, receiver)
    }
}

impl TtsProvider for RecordingTts {
    fn name(&self) -> &str {
        "recording-fake-tts"
    }

    fn capabilities(&self) -> TtsCapabilities {
        TtsCapabilities {
            offline: true,
            streaming: false,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        vec![Language::English, Language::French]
    }

    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        request.validate().map_err(VoiceError::InvalidConfig)?;
        cancel.check()?;
        self.sender
            .send(request.text.clone())
            .map_err(|_| VoiceError::Disconnected)?;
        Ok(AudioData::synthetic_tone(16_000, 120, 660.0))
    }
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let vault = directory.path().join("vault");
    fs::create_dir(&vault).unwrap();
    let note = vault.join("Shopping.md");
    fs::write(&note, "Milk and bread.\nBuy coffee.\n").unwrap();
    Fixture {
        _directory: directory,
        vault,
        note,
    }
}

fn adapter(vault: &Path) -> HostCoreAdapter {
    HostCoreAdapter::with_app_launcher_and_notes(
        VoiceAppTable::default(),
        Arc::new(RecordingLauncher::default()),
        NoteVault::new(vault),
    )
    .unwrap()
}

fn spoken_response(adapter: &HostCoreAdapter, text: &str) -> String {
    static NEXT_SEGMENT: AtomicU64 = AtomicU64::new(1);
    let mut transcription = Transcription::new(
        NEXT_SEGMENT.fetch_add(1, Ordering::Relaxed),
        text.to_string(),
        Language::English,
        "fake-pipeline".to_string(),
    );
    transcription.is_final = true;
    let directive = adapter
        .handle_event(
            &VoiceInputEvent::TranscriptionFinal {
                contract_version: VOICE_CONTRACT_VERSION.to_string(),
                transcription,
            },
            &CancellationToken::new(),
        )
        .unwrap();
    let CoreDirective::Speak(request) = directive else {
        panic!("expected speech for {text}");
    };
    request.text
}

#[test]
fn fake_pipeline_reads_note_by_name_without_confirmation_or_writes() {
    let fixture = fixture();
    let before = fs::read(&fixture.note).unwrap();
    let (tts, requests) = RecordingTts::channel();
    let host = VoiceHost::with_core(
        PipelineConfig::default(),
        Arc::new(FakeAudioInput::new(Vec::new(), Duration::ZERO)),
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        Arc::new(adapter(&fixture.vault)),
        Arc::new(tts),
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();

    host.submit_text("read my note shopping aloud", Language::English)
        .unwrap();
    let first = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(first, "Reading note Shopping. Milk and bread. Buy coffee.");
    assert_eq!(host.pending_confirmation_id().unwrap(), None);

    host.submit_text("read my note aloud shopping", Language::English)
        .unwrap();
    let second = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(second, first);
    assert_eq!(fs::read(&fixture.note).unwrap(), before);
    assert_eq!(fs::read_dir(&fixture.vault).unwrap().count(), 1);
}

#[test]
fn missing_ambiguous_and_path_like_names_receive_spoken_errors() {
    let fixture = fixture();
    let adapter = adapter(&fixture.vault);

    let response = spoken_response(&adapter, "read my note aloud");
    assert!(response.contains("read my note NAME aloud"));
    let response = spoken_response(&adapter, "read my note missing aloud");
    assert!(response.contains("no Markdown note named 'missing' was found"));
    let secret = fixture.vault.parent().unwrap().join("secret.md");
    fs::write(secret, "TOP-SECRET").unwrap();
    let response = spoken_response(&adapter, "read my note ../secret aloud");
    assert!(response.contains("must be a file name, not a path"));
    assert!(!response.contains("TOP-SECRET"));

    let archive = fixture.vault.join("Archive");
    fs::create_dir(&archive).unwrap();
    fs::write(archive.join("shopping.markdown"), "Duplicate").unwrap();
    let response = spoken_response(&adapter, "read my note SHOPPING aloud");
    assert!(response.contains("more than one note named 'SHOPPING' was found"));
    assert!(response.contains("Archive"));
    assert!(response.contains("shopping.markdown"));
}

#[test]
fn note_read_limits_and_empty_files_are_enforced() {
    let fixture = fixture();
    let vault = NoteVault::new(&fixture.vault);

    let large = fixture.vault.join("Large.md");
    fs::write(&large, "x".repeat(MAX_NOTE_CHARS + 1)).unwrap();
    let error = vault.read_by_name("large").unwrap_err();
    assert!(error.contains("7000-character speech limit"));

    let empty = fixture.vault.join("Empty.md");
    fs::write(&empty, " \n\t ").unwrap();
    let error = vault.read_by_name("empty").unwrap_err();
    assert!(error.contains("is empty"));

    let control = fixture.vault.join("Control.md");
    fs::write(&control, b"bad\0text").unwrap();
    let error = vault.read_by_name("control").unwrap_err();
    assert!(error.contains("unsupported control characters"));

    let error = vault.read_by_name(&"x".repeat(129)).unwrap_err();
    assert!(error.contains("128-character limit"));
}
