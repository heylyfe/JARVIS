use jarvis_host::{
    run_host, run_host_watched, ActivityPoll, FakeAudioInput, FixedActivity, HostControl,
    HostCoreAdapter, HostRenderer, HostWatch, HotkeyBackend, NoopHotkey, ResourceEngineActivity,
    VoiceHost,
};
use jarvis_settings::settings::{JarvisSettings, Paths, QuietHoursConfig};
use jarvis_pill::{PillConfig, PillFrame, PillInput, PillModel, PillState};
use lyfe_voice::asr::MockAsrProvider;
use lyfe_voice::contract::{Language, Transcription, VoiceInputEvent, VOICE_CONTRACT_VERSION};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::io::{AudioDeviceInfo, AudioInput, NullAudioOutput};
use lyfe_voice::pipeline::{CaptureMode, PipelineConfig};
use lyfe_voice::tts::MockTtsProvider;
use lyfe_voice::wake_word::DisabledWakeWord;
use lyfe_voice::{AudioData, CancellationToken, VoiceResult};
use notifications_core::{FixedPresence, PolicyState, SystemPresence};
use resource_engine::{
    FakeSensorSource, ForegroundSignal, GpuMemorySignal, MemorySignal, PolicyConfig, PowerSignal,
    SensorError, SensorSource, SignalSample, GIB,
};
use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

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

fn config() -> PipelineConfig {
    PipelineConfig {
        capture_mode: CaptureMode::PushToTalk,
        language: Language::English,
        barge_in: false,
        ..PipelineConfig::default()
    }
}

fn host_with_input(input: Arc<dyn AudioInput>) -> VoiceHost {
    VoiceHost::new(
        config(),
        input,
        Arc::new(MockAsrProvider::new("hello", Language::English)),
        Arc::new(MockTtsProvider::default()),
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap()
}

#[test]
fn mic_test_shows_listening_pill_and_fake_level_meter() {
    let host = host_with_input(Arc::new(FakeAudioInput::mic_test()));
    let (_sender, controls) = mpsc::channel();
    let mut activity = FixedActivity::new(PolicyState::Normal);
    let presence = FixedPresence(SystemPresence::Available);
    let mut renderer = TestRenderer::default();
    let mut hotkey = NoopHotkey;
    let metrics = run_host(
        host,
        &mut renderer,
        &mut activity,
        &presence,
        &mut hotkey,
        PillConfig::default(),
        controls,
        true,
    )
    .unwrap();
    assert!(metrics.audio_samples > 0);
    assert!(renderer
        .frames
        .iter()
        .any(|frame| { frame.state == PillState::Listening && frame.level > 0.0 }));
    assert!(renderer.hides > 0, "overlay must be hidden on exit");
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
        Err(lyfe_voice::VoiceError::Cancelled)
    }
}

#[test]
fn quit_cancels_voice_joins_and_hides() {
    let (started_sender, started) = mpsc::channel();
    let host = host_with_input(Arc::new(BlockingInput {
        started: started_sender,
    }));
    let (control_sender, controls) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut activity = FixedActivity::new(PolicyState::Normal);
        let presence = FixedPresence(SystemPresence::Available);
        let mut renderer = TestRenderer::default();
        let mut hotkey = NoopHotkey;
        let result = run_host(
            host,
            &mut renderer,
            &mut activity,
            &presence,
            &mut hotkey,
            PillConfig::default(),
            controls,
            false,
        );
        (result, renderer)
    });
    started.recv_timeout(Duration::from_secs(1)).unwrap();
    control_sender.send(HostControl::Quit).unwrap();
    let (result, renderer) = handle.join().unwrap();
    result.unwrap();
    assert!(renderer.hides > 0);
}

#[test]
fn resource_engine_gaming_hides_pill_unless_opted_in() {
    let sensors = FakeSensorSource::new(vec![normal_at(0), game_at(1), game_at(6)]);
    let mut activity = ResourceEngineActivity::new(PolicyConfig::default(), sensors).unwrap();
    assert_eq!(activity.state(), PolicyState::Gaming);
    let t0 = Instant::now();
    let mut model = PillModel::new(
        PillConfig {
            reduced_motion: true,
            ..PillConfig::default()
        },
        t0,
    );
    let _ = model.apply(PillInput::Woken, t0);

    assert_eq!(activity.poll().unwrap(), PolicyState::Normal);
    model.set_presence(SystemPresence::Available, activity.state());
    assert!(model.frame(t0).is_some());
    assert_eq!(activity.poll().unwrap(), PolicyState::Normal);
    model.set_presence(SystemPresence::Available, activity.state());
    assert!(model.frame(t0).is_some());
    assert_eq!(activity.poll().unwrap(), PolicyState::Gaming);
    model.set_presence(SystemPresence::Available, activity.state());
    assert!(model.frame(t0).is_none());

    let mut opted_in = PillModel::new(
        PillConfig {
            reduced_motion: true,
            show_over_fullscreen: true,
            ..PillConfig::default()
        },
        t0,
    );
    let _ = opted_in.apply(PillInput::Woken, t0);
    opted_in.set_presence(SystemPresence::Available, PolicyState::Gaming);
    assert!(opted_in.frame(t0).is_some());
}

struct FailOnceSensor {
    failed: bool,
    sample: u64,
}

impl SensorSource for FailOnceSensor {
    fn next_sample(&mut self) -> Result<Option<SignalSample>, SensorError> {
        if !self.failed {
            self.failed = true;
            return Err(SensorError::Unavailable);
        }
        self.sample += 1;
        Ok(Some(normal_at(self.sample)))
    }
}

#[test]
fn resource_sensor_failure_hides_then_recovers() {
    let mut activity = ResourceEngineActivity::new(
        PolicyConfig::default(),
        FailOnceSensor {
            failed: false,
            sample: 0,
        },
    )
    .unwrap();
    assert!(activity.poll().is_err());
    assert_eq!(activity.state(), PolicyState::Gaming);
    assert_eq!(activity.poll().unwrap(), PolicyState::Gaming);
    assert_eq!(activity.poll().unwrap(), PolicyState::Normal);
}

#[test]
fn real_core_adapter_turns_final_transcript_into_speech() {
    let adapter = HostCoreAdapter::new().unwrap();
    let mut transcription = Transcription::new(
        7,
        "hello".to_string(),
        Language::English,
        "fake-test".to_string(),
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
        panic!("expected speech directive");
    };
    assert!(!request.text.trim().is_empty());
    assert_eq!(request.segment_id, Some(7));
}

struct FakeHotkey {
    sender: mpsc::Sender<HostControl>,
    controls: VecDeque<HostControl>,
    pumps: usize,
}

impl HotkeyBackend for FakeHotkey {
    fn pump(&mut self) -> Result<(), String> {
        self.pumps += 1;
        if let Some(control) = self.controls.pop_front() {
            self.sender
                .send(control)
                .map_err(|_| "fake hotkey receiver disconnected".to_string())?;
            thread::sleep(Duration::from_millis(30));
        }
        Ok(())
    }
}

#[test]
fn quiet_hours_dim_the_pill_and_new_pill_notices_show_once() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::custom(
        dir.path().join("Jarvis/settings.json"),
        dir.path().join("Jarvis/models"),
        None,
    );
    let (mut settings, _) = JarvisSettings::load(&paths).unwrap();
    settings.quiet_hours = QuietHoursConfig {
        enabled: true,
        start: "11:00".to_string(),
        end: "13:00".to_string(),
    };
    settings.save(&paths).unwrap();
    std::fs::write(&paths.pill_events, "{\"text\":\"Old notice\"}\n").unwrap();

    let watch = HostWatch::new(paths.clone()).with_fixed_minute(12 * 60);
    let pill_events = paths.pill_events.clone();
    let (started_sender, started) = mpsc::channel();
    let host = host_with_input(Arc::new(BlockingInput {
        started: started_sender,
    }));
    let (control_sender, controls) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut activity = FixedActivity::new(PolicyState::Normal);
        let presence = FixedPresence(SystemPresence::Available);
        let mut renderer = TestRenderer::default();
        let mut hotkey = NoopHotkey;
        let result = run_host_watched(
            host,
            &mut renderer,
            &mut activity,
            &presence,
            &mut hotkey,
            PillConfig {
                reduced_motion: true,
                // Keep the pill on screen while idle so the test can see dimming.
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
    thread::sleep(Duration::from_millis(150));
    {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&pill_events)
            .unwrap();
        writeln!(file, "{{\"text\":\"Download finished\"}}").unwrap();
    }
    thread::sleep(Duration::from_millis(1_300));
    control_sender.send(HostControl::Quit).unwrap();
    let (result, renderer) = handle.join().unwrap();
    result.unwrap();

    assert!(
        renderer.frames.iter().any(|frame| frame.dimmed),
        "quiet hours dim the pill"
    );
    let notices: Vec<&str> = renderer
        .frames
        .iter()
        .filter_map(|frame| frame.notice.as_deref())
        .collect();
    assert!(
        notices.contains(&"Download finished"),
        "new pill notice is shown: {notices:?}"
    );
    assert!(
        !notices.contains(&"Old notice"),
        "lines written before the host started do not replay: {notices:?}"
    );
    assert!(renderer.frames.iter().all(|frame| frame.dimmed),
        "every frame seen in quiet hours is dimmed");
}

#[test]
fn fake_hotkey_drives_push_to_talk_edges_through_host_loop() {
    let (started_sender, started) = mpsc::channel();
    let host = host_with_input(Arc::new(BlockingInput {
        started: started_sender,
    }));
    let (control_sender, controls) = mpsc::channel();
    let mut hotkey = FakeHotkey {
        sender: control_sender,
        controls: VecDeque::from([
            HostControl::SetPushToTalk(true),
            HostControl::SetPushToTalk(true),
            HostControl::SetPushToTalk(false),
            HostControl::SetPushToTalk(false),
            HostControl::Quit,
        ]),
        pumps: 0,
    };
    let mut activity = FixedActivity::new(PolicyState::Normal);
    let presence = FixedPresence(SystemPresence::Available);
    let mut renderer = TestRenderer::default();
    run_host(
        host,
        &mut renderer,
        &mut activity,
        &presence,
        &mut hotkey,
        PillConfig::default(),
        controls,
        false,
    )
    .unwrap();

    assert!(started.try_recv().is_ok());
    assert_eq!(hotkey.pumps, 5);
    assert!(renderer
        .frames
        .iter()
        .any(|frame| frame.state == PillState::Listening));
    assert!(renderer.hides > 0);
}

fn normal_at(seconds: u64) -> SignalSample {
    SignalSample {
        at: Duration::from_secs(seconds),
        memory: MemorySignal {
            commit_bytes: 8 * GIB,
            commit_limit_bytes: 16 * GIB,
            available_bytes: 8 * GIB,
            low_memory_event: false,
        },
        cpu_utilization: Some(resource_engine::Utilization::from_basis_points(1_000)),
        gpu_utilization: Some(resource_engine::Utilization::from_basis_points(1_000)),
        gpu_memory: GpuMemorySignal {
            local_usage_bytes: Some(0),
            local_budget_bytes: Some(6 * GIB),
            non_local_usage_bytes: Some(0),
            non_local_budget_bytes: Some(8 * GIB),
            budget_changed: false,
        },
        foreground: ForegroundSignal::NoGameEvidence,
        power: PowerSignal::Ac,
        idle_profile: false,
    }
}

fn game_at(seconds: u64) -> SignalSample {
    let mut sample = normal_at(seconds);
    sample.foreground = ForegroundSignal::GameEvidence;
    sample
}
