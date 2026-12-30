//! Regression tests for the v0.3.0 batch-two bug hunt: timers through the
//! real host loop, missed timers across a restart, bad reminder clocks, quiet
//! hours with a ringing timer, GPU answers without the Monitor, and one run
//! with the panic key across the desktop-agent port.

use jarvis_host::{
    run_host_watched, FixedActivity, HostCoreAdapter, HostControl, HostRenderer, HostWatch,
    MonitorSource, NoopHotkey, QuietTts, VoiceHost,
};
use jarvis_pill::{PillConfig, PillFrame};
use jarvis_settings::settings::{JarvisSettings, Paths, QuietHoursConfig};
use lyfe_voice::asr::MockAsrProvider;
use lyfe_voice::contract::{
    Language, Transcription, TtsRequest, VoiceInputEvent, VOICE_CONTRACT_VERSION,
};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::io::{AudioDeviceInfo, AudioInput, NullAudioOutput};
use lyfe_voice::pipeline::{CaptureMode, PipelineConfig};
use lyfe_voice::tts::{TtsCapabilities, TtsProvider};
use lyfe_voice::wake_word::DisabledWakeWord;
use lyfe_voice::{AudioData, CancellationToken};
use notifications_core::{FixedPresence, PolicyState, SystemPresence};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

fn config() -> PipelineConfig {
    PipelineConfig {
        capture_mode: CaptureMode::PushToTalk,
        language: Language::English,
        barge_in: false,
        ..PipelineConfig::default()
    }
}

struct BlockingInput {
    started: mpsc::Sender<()>,
}

impl AudioInput for BlockingInput {
    fn name(&self) -> &str {
        "blocking-test-input"
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        Ok(Vec::new())
    }

    fn capture(
        &self,
        _device_id: Option<&str>,
        _target_sample_rate: u32,
        cancel: &CancellationToken,
        _on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        let _ = self.started.send(());
        while !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(5));
        }
        Err(VoiceError::Cancelled)
    }
}

#[derive(Default)]
struct TestRenderer {
    frames: Vec<PillFrame>,
    hides: usize,
}

impl HostRenderer for TestRenderer {
    fn show(&mut self, frame: &PillFrame) -> Result<(), String> {
        self.frames.push(frame.clone());
        Ok(())
    }

    fn hide(&mut self) -> Result<(), String> {
        self.hides += 1;
        Ok(())
    }
}

struct RecordingTts {
    sender: mpsc::Sender<String>,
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

fn write_timer(paths: &Paths, due_ms: i64) {
    std::fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    let timers = paths.config_file.parent().unwrap().join("voice-timers.json");
    std::fs::write(
        &timers,
        serde_json::json!({
            "version": 1,
            "timers": [{
                "id": 1,
                "kind": "timer",
                "label": "",
                "due_ms": due_ms,
                "created_ms": due_ms - 60_000,
            }]
        })
        .to_string(),
    )
    .unwrap();
}

fn run_timer(due_ms: i64, quiet: bool) -> (Vec<PillFrame>, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::custom(
        dir.path().join("Jarvis/settings.json"),
        dir.path().join("Jarvis/models"),
        None,
    );
    let (mut settings, _) = JarvisSettings::load(&paths).unwrap();
    if quiet {
        settings.quiet_hours = QuietHoursConfig {
            enabled: true,
            start: "22:00".into(),
            end: "07:00".into(),
        };
    }
    settings.save(&paths).unwrap();
    write_timer(&paths, due_ms);

    let mut core = HostCoreAdapter::new().unwrap();
    core.use_jarvis_paths(&paths);
    let (tts, spoken) = mpsc::channel();
    let tts = Arc::new(RecordingTts { sender: tts });
    let (started_sender, started) = mpsc::channel();
    let host = VoiceHost::with_core(
        config(),
        Arc::new(BlockingInput {
            started: started_sender,
        }),
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        Arc::new(core),
        tts,
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();
    let watch = HostWatch::new(paths).with_fixed_minute(23 * 60);
    let (control_sender, controls) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut renderer = TestRenderer::default();
        let mut activity = FixedActivity::new(PolicyState::Normal);
        let presence = FixedPresence(SystemPresence::Available);
        let mut hotkey = NoopHotkey;
        let result = run_host_watched(
            host,
            &mut renderer,
            &mut activity,
            &presence,
            &mut hotkey,
            PillConfig {
                reduced_motion: true,
                full_access: true,
                ..PillConfig::default()
            },
            controls,
            false,
            Some(watch),
        );
        (result, renderer)
    });
    started.recv_timeout(Duration::from_secs(1)).unwrap();
    thread::sleep(Duration::from_millis(800));
    control_sender.send(HostControl::Quit).unwrap();
    let (result, renderer) = handle.join().unwrap();
    result.unwrap();
    let spoken: Vec<String> = spoken.try_iter().collect();
    (renderer.frames, spoken)
}

fn notices(frames: &[PillFrame]) -> Vec<String> {
    frames
        .iter()
        .filter_map(|frame| frame.notice.clone())
        .collect()
}

/// Scenario: a timer saved by voice is never fired by the host loop.
#[test]
fn a_saved_timer_fires_through_the_host_loop() {
    let now = chrono::Local::now().timestamp_millis();
    let (frames, spoken) = run_timer(now + 300, false);
    let notices = notices(&frames);
    assert!(notices.iter().any(|text| text == "Timer finished"), "{notices:?}");
    assert!(
        spoken.iter().any(|text| text.contains("Timer finished")),
        "{spoken:?}"
    );
}

/// Scenario: quiet hours plus a ringing (overdue) timer. The timer must still
/// show its pill notice, and it must not make a sound.
#[test]
fn an_overdue_timer_in_quiet_hours_shows_the_pill_notice_without_speaking() {
    let now = chrono::Local::now().timestamp_millis();
    let (frames, spoken) = run_timer(now - 5_000, true);
    let notices = notices(&frames);
    assert!(notices.iter().any(|text| text == "Timer finished"), "{notices:?}");
    assert!(
        spoken.is_empty(),
        "quiet hours must stay silent for a ringing timer: {spoken:?}"
    );
    assert!(
        frames.iter().any(|frame| frame.dimmed),
        "quiet hours dim the pill"
    );
}

/// Scenario: a timer set while quiet hours are on. The confirmation is silent,
/// and when the timer rings the pill shows it without a sound.
#[test]
fn a_timer_set_inside_quiet_hours_confirms_silently_and_rings_without_sound() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::custom(
        dir.path().join("Jarvis/settings.json"),
        dir.path().join("Jarvis/models"),
        None,
    );
    let (mut settings, _) = JarvisSettings::load(&paths).unwrap();
    settings.quiet_hours = QuietHoursConfig {
        enabled: true,
        start: "22:00".into(),
        end: "07:00".into(),
    };
    settings.save(&paths).unwrap();

    // Set the timer the same way a voice command does, timed to ring in 400 ms.
    let mut core = HostCoreAdapter::new().unwrap();
    core.use_jarvis_paths(&paths);
    let fake_now = chrono::Local::now() - chrono::Duration::minutes(5)
        + chrono::Duration::milliseconds(400);
    let answer = core
        .timer_answer("set a timer for 5 minutes", fake_now)
        .expect("a timer command");
    assert_eq!(answer, "Timer set for 5 minutes.");
    let timer_file = paths.config_file.parent().unwrap().join("voice-timers.json");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&timer_file).unwrap()).unwrap();
    assert_eq!(saved["timers"].as_array().unwrap().len(), 1);

    let (tts, spoken) = mpsc::channel();
    let raw_tts = Arc::new(RecordingTts { sender: tts });
    let quiet = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let tts: Arc<dyn TtsProvider> = Arc::new(QuietTts::new(raw_tts, Arc::clone(&quiet)));
    let (started_sender, started) = mpsc::channel();
    let host = VoiceHost::with_core(
        config(),
        Arc::new(BlockingInput {
            started: started_sender,
        }),
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        Arc::new(core),
        tts,
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();
    let watch = HostWatch::new(paths)
        .with_fixed_minute(23 * 60)
        .with_quiet_flag(Arc::clone(&quiet));
    let (control_sender, controls) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut renderer = TestRenderer::default();
        let mut activity = FixedActivity::new(PolicyState::Normal);
        let presence = FixedPresence(SystemPresence::Available);
        let mut hotkey = NoopHotkey;
        let result = run_host_watched(
            host,
            &mut renderer,
            &mut activity,
            &presence,
            &mut hotkey,
            PillConfig {
                reduced_motion: true,
                full_access: true,
                ..PillConfig::default()
            },
            controls,
            false,
            Some(watch),
        );
        (result, renderer)
    });
    started.recv_timeout(Duration::from_secs(1)).unwrap();
    thread::sleep(Duration::from_millis(800));
    control_sender.send(HostControl::Quit).unwrap();
    let (result, renderer) = handle.join().unwrap();
    result.unwrap();

    let spoken: Vec<String> = spoken.try_iter().collect();
    assert!(spoken.is_empty(), "quiet hours must stay silent: {spoken:?}");
    assert!(
        renderer.frames.iter().any(|frame| frame.dimmed),
        "quiet hours dim the pill"
    );
    let notices = notices(&renderer.frames);
    assert!(
        notices.iter().any(|text| text == "Timer finished"),
        "a timer set in quiet hours must still ring on the pill: {notices:?}"
    );
    assert!(quiet.load(std::sync::atomic::Ordering::Acquire));
}

/// Scenario: a timer saved but not fired before a restart must not fire twice.
#[test]
fn a_timer_fires_once_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::custom(
        dir.path().join("Jarvis/settings.json"),
        dir.path().join("Jarvis/models"),
        None,
    );
    let due = chrono::Local::now().timestamp_millis() - 1_000;
    write_timer(&paths, due);
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter.use_jarvis_paths(&paths);
    let alerts = adapter.poll_voice_timers(due + 1);
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].speech, "Timer finished.");
    let mut restarted = HostCoreAdapter::new().unwrap();
    restarted.use_jarvis_paths(&paths);
    assert!(
        restarted.poll_voice_timers(due + 10_000).is_empty(),
        "fired timer was saved as removed"
    );
}

/// Scenario: Linux has no Clock app, so an alarm in Clock's file must ring
/// from the host, once. Before, JARVIS said "Alarm set" and nothing rang.
#[test]
fn the_host_rings_what_is_due_in_clocks_file_once() {
    use daily_core::clock::{Clock, ClockNow};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clock.json");
    let start = ClockNow {
        unix_ms: 1_800_000_000_000,
        local_minute: 0,
    };
    let mut clock = Clock::default();
    clock.start_timer("tea".into(), 30_000, start).unwrap();
    clock.save(&file).unwrap();
    let adapter = HostCoreAdapter::new().unwrap();
    let start = start.unix_ms as i64;
    assert!(adapter.poll_voice_timers(start + 40_000).is_empty(), "off");
    adapter.ring_clock(file.clone());
    assert!(adapter.poll_voice_timers(start + 20_000).is_empty());
    let alerts = adapter.poll_voice_timers(start + 31_000);
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].speech, "Timer finished: tea.");
    assert!(adapter.poll_voice_timers(start + 40_000).is_empty());
    let restarted = HostCoreAdapter::new().unwrap();
    restarted.ring_clock(file);
    assert!(restarted.poll_voice_timers(start + 50_000).is_empty());
}

/// Scenario: phrases only Clock's parser knows must reach it, and not be
/// refused by the strict one.
#[test]
fn the_strict_timer_parser_leaves_clocks_phrases_to_clock() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::custom(
        dir.path().join("Jarvis/settings.json"),
        dir.path().join("Jarvis/models"),
        None,
    );
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter.use_jarvis_paths(&paths);
    let answer = |text: &str| adapter.timer_answer(text, chrono::Local::now());
    for text in [
        "set a timer for 30 seconds",
        "set a timer for 5 minutes for the pasta",
        "remind me in 20 minutes to call Sam",
        "cancel the timer",
        "cancel all timers",
    ] {
        assert_eq!(answer(text), None, "{text}");
    }
    assert!(answer("set a timer").is_some());
    assert!(answer("set a timer for 5 minutes").is_some());
    assert_eq!(answer("cancel the timer").as_deref(), Some("Timer cancelled."));
}

struct NoMonitor;
impl MonitorSource for NoMonitor {
    fn monitor(&self) -> Option<serde_json::Value> {
        None
    }
}

fn transcription(id: u64, text: &str) -> VoiceInputEvent {
    let mut transcription =
        Transcription::new(id, text.into(), Language::English, "fake-voice".into());
    transcription.is_final = true;
    transcription.detected_language = Some(Language::English);
    VoiceInputEvent::TranscriptionFinal {
        contract_version: VOICE_CONTRACT_VERSION.into(),
        transcription,
    }
}

fn handle(adapter: &HostCoreAdapter, id: u64, text: &str) -> String {
    match adapter
        .handle_event(&transcription(id, text), &CancellationToken::new())
        .unwrap()
    {
        CoreDirective::Speak(request) => request.text,
        other => format!("OTHER {other:?}"),
    }
}

#[test]
fn a_timer_request_saves_and_answers() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::custom(
        dir.path().join("Jarvis/settings.json"),
        dir.path().join("Jarvis/models"),
        None,
    );
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter.use_jarvis_paths(&paths);
    let answer = handle(&adapter, 1, "set a timer for 20 minutes");
    assert_eq!(answer, "Timer set for 20 minutes.");
    let file = dir.path().join("Jarvis/voice-timers.json");
    assert!(file.exists());
    let now = chrono::Local::now().timestamp_millis();
    assert_eq!(adapter.poll_voice_timers(now + 21 * 60_000).len(), 1);
}

/// Scenario: a reminder with a bad clock time must ask again and save nothing.
#[test]
fn a_bad_reminder_clock_asks_again_and_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::custom(
        dir.path().join("Jarvis/settings.json"),
        dir.path().join("Jarvis/models"),
        None,
    );
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter.use_jarvis_paths(&paths);
    for text in [
        "remind me at 4:99 to call mum",
        "remind me at 25 to call mum",
        "remind me at 24:00 to call mum",
        "remind me at 4:5x to call mum",
        "remind me at 13 pm to call mum",
        "remind me at 0:30 to call mum",
    ] {
        let answer = handle(&adapter, 1, text);
        assert!(
            answer.contains("Say a reminder like"),
            "{text}: {answer}"
        );
    }
    assert!(!dir.path().join("Jarvis/voice-timers.json").exists());
}

/// Scenario: the GPU question when the Monitor has stopped answering.
#[test]
fn gpu_question_with_the_monitor_stopped_says_not_reported() {
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter.use_monitor_source(Arc::new(NoMonitor));
    let answer = handle(&adapter, 1, "what's eating my GPU?");
    assert_eq!(answer.matches("not reported").count(), 5, "{answer}");
    assert!(answer.starts_with("The monitor is not answering."), "{answer}");
}
