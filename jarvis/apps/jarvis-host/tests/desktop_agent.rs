use jarvis_core::model::mock::{ScriptedProvider, ScriptedProviderHandle};
use jarvis_core::model::{ModelRole, ModelSpec};
use jarvis_core::{CancelToken, CoreError, Result as CoreResult};
use jarvis_host::{
    run_host, DesktopAgentPort, DesktopJobCard, DesktopTask, FakeAudioInput, FixedActivity,
    HostControl, HostCoreAdapter, HostRenderer, MonitorSource, NoopHotkey, VoiceHost,
};
use jarvis_pill::{PillConfig, PillFrame, PillState};
use lyfe_voice::asr::MockAsrProvider;
use lyfe_voice::contract::{Language, Transcription, VoiceInputEvent, VOICE_CONTRACT_VERSION};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::io::{AudioDeviceInfo, AudioInput, NullAudioOutput};
use lyfe_voice::pipeline::{CaptureMode, PipelineConfig};
use lyfe_voice::tts::{MockTtsProvider, TtsCapabilities, TtsProvider};
use lyfe_voice::wake_word::DisabledWakeWord;
use lyfe_voice::{AudioData, CancellationToken, TtsRequest, VoiceError, VoiceResult};
use notifications_core::{FixedPresence, SystemPresence};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Default)]
struct FakeState {
    calls: Vec<String>,
    status: Option<DesktopTask>,
}

#[derive(Default)]
struct FakePort {
    state: Mutex<FakeState>,
    cancel_on_run: bool,
    fail_stop: bool,
    fail_freeze: bool,
    fail_resume: bool,
    echo_down: AtomicBool,
}

impl FakePort {
    fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }

    fn run_count(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|call| call.starts_with("run:"))
            .count()
    }

    fn finish(&self) {
        let mut state = self.state.lock().unwrap();
        let mut task = state.status.clone().unwrap();
        task.state = "done".into();
        task.outcome = Some("completed".into());
        state.status = Some(task);
    }
}

impl DesktopAgentPort for FakePort {
    fn run_task(&self, task: &str, cancel: &CancelToken) -> CoreResult<DesktopTask> {
        cancel.check()?;
        let accepted = DesktopTask {
            id: 41,
            title: task.into(),
            state: "running".into(),
            outcome: None,
            notes: Vec::new(),
            job_card: None,
        };
        let mut state = self.state.lock().unwrap();
        state.calls.push(format!("run:{task}"));
        state.status = Some(accepted.clone());
        drop(state);
        if self.cancel_on_run {
            cancel.cancel();
        }
        Ok(accepted)
    }

    fn task_status(&self, id: u64, cancel: &CancelToken) -> CoreResult<DesktopTask> {
        cancel.check()?;
        if self.echo_down.load(Ordering::SeqCst) {
            return Err(CoreError::ToolFailed("Desktop Agent is not running".into()));
        }
        let state = self.state.lock().unwrap();
        state
            .status
            .clone()
            .filter(|task| task.id == id)
            .ok_or_else(|| CoreError::ToolFailed("unknown task: not started in this app session".into()))
    }

    fn stop(&self, cancel: &CancelToken) -> CoreResult<()> {
        cancel.check()?;
        let mut state = self.state.lock().unwrap();
        state.calls.push("stop".into());
        if self.echo_down.load(Ordering::SeqCst) {
            return Err(CoreError::ToolFailed("Desktop Agent is not running".into()));
        }
        if self.fail_stop {
            return Err(CoreError::ToolFailed("fake stop failed".into()));
        }
        if let Some(task) = state.status.as_mut() {
            task.state = "stopped".into();
            task.outcome = Some("stopped".into());
        }
        Ok(())
    }

    fn freeze(&self) -> CoreResult<bool> {
        self.state.lock().unwrap().calls.push("freeze".into());
        if self.fail_freeze {
            return Err(CoreError::ToolFailed(
                "Echo is not connected to a session".into(),
            ));
        }
        Ok(true)
    }

    fn resume(&self) -> CoreResult<bool> {
        self.state.lock().unwrap().calls.push("resume".into());
        if self.fail_resume {
            return Err(CoreError::ToolFailed("fake resume failed".into()));
        }
        Ok(true)
    }

    fn active_task(&self) -> CoreResult<bool> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .status
            .as_ref()
            .is_some_and(|task| task.state == "running" || task.state == "paused"))
    }

    fn is_synthetic(&self) -> bool {
        true
    }
}

#[derive(Default)]
struct FakeBridge {
    engine_calls: Mutex<Vec<String>>,
    fail_stop: Mutex<Option<String>>,
    fail_start: Mutex<Option<String>>,
}

impl MonitorSource for FakeBridge {
    fn monitor(&self) -> Option<serde_json::Value> {
        None
    }

    fn engine_stop(&self) -> Result<(), String> {
        self.engine_calls.lock().unwrap().push("stop".into());
        match self.fail_stop.lock().unwrap().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn engine_start(&self) -> Result<(), String> {
        self.engine_calls.lock().unwrap().push("start".into());
        match self.fail_start.lock().unwrap().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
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

fn directive_text(directive: CoreDirective) -> String {
    match directive {
        CoreDirective::Speak(request) => request.text,
        CoreDirective::None => String::new(),
        CoreDirective::CancelSpeech { reason } => reason,
    }
}

fn handle(adapter: &HostCoreAdapter, id: u64, text: &str) -> String {
    directive_text(
        adapter
            .handle_event(&transcription(id, text), &CancellationToken::new())
            .unwrap(),
    )
}

fn model_spec() -> ModelSpec {
    ModelSpec {
        id: "primary".into(),
        role: ModelRole::Core,
        estimated_resident_bytes: 1,
        estimated_dedicated_vram_bytes: 0,
        estimated_shared_vram_bytes: 0,
        context_tokens: 4096,
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "waited too long for: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn response(text: &str) -> String {
    serde_json::json!({ "type": "response", "text": text }).to_string()
}

fn desktop_agent_call(task: &str) -> String {
    serde_json::json!({
        "type": "tool_call",
        "tool": "desktop_agent",
        "arguments": { "task": task }
    })
    .to_string()
}

fn adapter_with_model(
    port: Arc<FakePort>,
    responses: Vec<String>,
) -> (HostCoreAdapter, ScriptedProviderHandle) {
    let (provider, model) = ScriptedProvider::new(responses);
    let mut adapter = HostCoreAdapter::with_desktop_agent(port).unwrap();
    adapter
        .attach_model(model_spec(), Box::new(provider), Language::English)
        .unwrap();
    adapter.rest_model(false);
    until("the model warm-up", || model.complete_count() >= 1);
    (adapter, model)
}

struct RecordingTts {
    seen: Arc<Mutex<Vec<String>>>,
    inner: MockTtsProvider,
}

impl TtsProvider for RecordingTts {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn capabilities(&self) -> TtsCapabilities {
        self.inner.capabilities()
    }

    fn supported_languages(&self) -> Vec<Language> {
        self.inner.supported_languages()
    }

    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        self.seen.lock().unwrap().push(request.text.clone());
        self.inner.synthesize(request, cancel)
    }
}

fn start_confirmed_task(adapter: &HostCoreAdapter) {
    let prompt = handle(adapter, 1, "Echo, open my inbox");
    assert!(prompt.contains("Confirmation required"), "{prompt}");
    let response = handle(adapter, 2, "confirm");
    assert!(response.contains("accepted"), "{response}");
}

#[test]
fn voice_command_requires_core_confirmation_before_starting() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    let prompt = handle(&adapter, 1, "Echo, open my inbox");
    assert!(prompt.contains("Confirmation required"), "{prompt}");
    assert!(prompt.contains("open my inbox"), "{prompt}");
    assert_eq!(port.run_count(), 0);
    assert!(adapter.pending_confirmation_id().unwrap().is_some());

    let response = handle(&adapter, 2, "confirm");
    assert!(response.contains("accepted"), "{response}");
    assert!(response.contains("asynchronous"), "{response}");
    assert_eq!(port.calls(), vec!["run:open my inbox"]);
    assert!(adapter.pending_confirmation_id().unwrap().is_none());
}

#[test]
fn screen_request_uses_the_attached_desktop_agent() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    let prompt = handle(&adapter, 1, "click the Help button");
    assert!(prompt.contains("Confirmation required"), "{prompt}");
    assert!(prompt.contains("click the Help button"), "{prompt}");
    assert_eq!(port.run_count(), 0);
    let response = handle(&adapter, 2, "confirm");
    assert!(response.contains("accepted"), "{response}");
    assert_eq!(port.calls(), vec!["run:click the Help button"]);
    assert!(adapter.pending_confirmation_id().unwrap().is_none());
}

#[test]
fn clear_screen_requests_go_to_core_instead_of_name_hint() {
    for (text, task) in [
        ("type hello in search", "type hello in search"),
        ("can you open notepad?", "can you open notepad?"),
        ("open notepad", "open notepad"),
    ] {
        let port = Arc::new(FakePort::default());
        let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
        let prompt = handle(&adapter, 1, text);
        assert!(prompt.contains("Confirmation required"), "{text}: {prompt}");
        assert!(!prompt.contains("Say Echo first"), "{text}: {prompt}");
        let response = handle(&adapter, 2, "confirm");
        assert!(response.contains("accepted"), "{text}: {response}");
        let calls = port.calls();
        if text == "can you open notepad?" {
            assert_eq!(calls.len(), 1, "{text}: {calls:?}");
            assert!(calls[0].contains("open notepad"), "{text}: {calls:?}");
        } else {
            assert_eq!(calls, vec![format!("run:{task}")], "{text}");
        }
    }
}

#[test]
fn a_task_lost_by_an_echo_restart_is_stopped_instead_of_blocking() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    start_confirmed_task(&adapter);
    // Echo restarted; its new session no longer knows the running task.
    port.state.lock().unwrap().status = None;
    let status = adapter.poll_desktop_task().unwrap().unwrap();
    assert_eq!(status.state, "stopped");
    assert!(
        status
            .notes
            .iter()
            .any(|note| note.contains("Echo session ended")),
        "{status:?}"
    );
    assert!(!port.calls().iter().any(|call| call == "stop"));
    // The next screen request is accepted instead of blocked as busy.
    let prompt = handle(&adapter, 3, "Echo, open my inbox");
    assert!(prompt.contains("Confirmation required"), "{prompt}");
    let response = handle(&adapter, 4, "confirm");
    assert!(response.contains("accepted"), "{response}");
    assert_eq!(port.run_count(), 2);
}

#[test]
fn a_task_is_cleared_when_echo_is_not_running() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    start_confirmed_task(&adapter);
    port.echo_down.store(true, Ordering::SeqCst);
    let status = adapter.poll_desktop_task().unwrap().unwrap();
    assert_eq!(status.state, "stopped");
    assert!(
        status
            .notes
            .iter()
            .any(|note| note.contains("Echo session ended")),
        "{status:?}"
    );
    let prompt = handle(&adapter, 3, "Echo, open my inbox");
    assert!(prompt.contains("Confirmation required"), "{prompt}");
    let response = handle(&adapter, 4, "confirm");
    assert!(response.contains("accepted"), "{response}");
    assert_eq!(port.run_count(), 2);
}

#[test]
fn cancel_still_clears_the_task_and_pending_when_echo_is_down() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    start_confirmed_task(&adapter);
    port.echo_down.store(true, Ordering::SeqCst);
    let response = handle(&adapter, 3, "cancel");
    assert!(response.contains("stopped"), "{response}");
    assert!(adapter.poll_desktop_task().unwrap().unwrap().state == "stopped");
}

#[test]
fn voice_cancel_stops_the_active_task() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    start_confirmed_task(&adapter);
    let response = handle(&adapter, 3, "cancel");
    assert!(response.contains("stopped"), "{response}");
    assert!(port.calls().iter().any(|call| call == "stop"));
    let status = adapter.poll_desktop_task().unwrap().unwrap();
    assert_eq!(status.state, "stopped");
}

#[test]
fn a_task_that_waits_for_continue_can_still_be_stopped_or_go_on() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    start_confirmed_task(&adapter);
    let set = |state: &str| {
        port.state.lock().unwrap().status.as_mut().unwrap().state = state.into();
        adapter.poll_desktop_task().unwrap().unwrap().state
    };
    assert_eq!(set("paused"), "paused");
    // The person pressed Continue on Echo's pill.
    assert_eq!(set("running"), "running");
    assert_eq!(set("paused"), "paused");
    assert!(handle(&adapter, 3, "cancel").contains("stopped"));
    assert!(port.calls().iter().any(|call| call == "stop"));
}

#[test]
fn bare_confirmation_words_with_nothing_pending_get_a_plain_reply() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    for word in ["yes", "no", "confirm", "deny", "Yes.", "DENY"] {
        let response = handle(&adapter, 1, word);
        assert!(response.contains("nothing waiting for confirmation"), "{word}: {response}");
        assert_eq!(port.run_count(), 0, "{word}");
        assert!(adapter.pending_confirmation_id().unwrap().is_none(), "{word}");
    }
}

#[test]
fn a_second_confirmation_after_one_was_used_gets_a_plain_reply() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    let prompt = handle(&adapter, 1, "Echo, open my inbox");
    assert!(prompt.contains("Confirmation required"), "{prompt}");
    let first = handle(&adapter, 2, "confirm");
    assert!(first.contains("accepted"), "{first}");
    let second = handle(&adapter, 3, "confirm");
    assert!(second.contains("nothing waiting for confirmation"), "{second}");
    assert_eq!(port.run_count(), 1);
}

#[test]
fn voice_cancel_drops_a_pending_confirmation() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    for word in ["stop", "Cancel."] {
        let prompt = handle(&adapter, 1, "Echo, open my inbox");
        assert!(prompt.contains("Confirmation required"), "{prompt}");
        let response = handle(&adapter, 2, word);
        assert!(response.contains("denied"), "{response}");
        assert!(adapter.pending_confirmation_id().unwrap().is_none());
    }
    let late = handle(&adapter, 3, "confirm");
    assert!(late.contains("nothing waiting for confirmation"), "{late}");
    assert_eq!(port.run_count(), 0);
}

#[test]
fn voice_cancellation_event_stops_the_active_task() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    start_confirmed_task(&adapter);
    let directive = adapter
        .handle_event(
            &VoiceInputEvent::Cancelled {
                contract_version: VOICE_CONTRACT_VERSION.into(),
                segment_id: Some(3),
                reason: "fake barge-in".into(),
            },
            &CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(directive, CoreDirective::None);
    assert!(port.calls().iter().any(|call| call == "stop"));
}

#[test]
fn cancellation_immediately_after_acceptance_still_requests_stop() {
    let port = Arc::new(FakePort {
        cancel_on_run: true,
        ..FakePort::default()
    });
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    let prompt = handle(&adapter, 1, "Echo, open my inbox");
    assert!(prompt.contains("Confirmation required"), "{prompt}");
    let _ = adapter.handle_event(&transcription(2, "confirm"), &CancellationToken::new());
    assert!(port.calls().iter().any(|call| call == "stop"));
}

#[test]
fn stop_failure_is_returned_to_the_voice_caller() {
    let port = Arc::new(FakePort {
        fail_stop: true,
        ..FakePort::default()
    });
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    start_confirmed_task(&adapter);
    let error = adapter
        .handle_event(&transcription(3, "cancel"), &CancellationToken::new())
        .unwrap_err();
    assert!(error.to_string().contains("fake stop failed"), "{error}");
}

#[test]
fn a_second_voice_task_is_refused_while_one_is_acting() {
    let port = Arc::new(FakePort::default());
    let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    start_confirmed_task(&adapter);
    let error = adapter
        .handle_event(
            &transcription(3, "Echo, open my calendar"),
            &CancellationToken::new(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("already acting"), "{error}");
    assert_eq!(port.run_count(), 1);
}

struct HoldInput;

impl AudioInput for HoldInput {
    fn name(&self) -> &str {
        "fake-hold-input"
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
        while !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(5));
        }
        Err(VoiceError::Cancelled)
    }
}

#[derive(Default)]
struct TestRenderer {
    frames: Vec<PillFrame>,
}

impl HostRenderer for TestRenderer {
    fn show(&mut self, frame: &PillFrame) -> Result<(), String> {
        self.frames.push(frame.clone());
        Ok(())
    }

    fn hide(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn host_pill_shows_thinking_acting_then_done() {
    let port = Arc::new(FakePort::default());
    let core = Arc::new(HostCoreAdapter::with_desktop_agent(port.clone()).unwrap());
    let config = PipelineConfig {
        capture_mode: CaptureMode::PushToTalk,
        language: Language::English,
        barge_in: false,
        ..PipelineConfig::default()
    };
    let host = VoiceHost::with_core(
        config,
        Arc::new(HoldInput),
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        core,
        Arc::new(MockTtsProvider::default()),
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();
    let (sender, controls) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        let mut renderer = TestRenderer::default();
        let mut activity = FixedActivity::new(notifications_core::PolicyState::Normal);
        let presence = FixedPresence(SystemPresence::Available);
        let mut hotkey = NoopHotkey;
        let result = run_host(
            host,
            &mut renderer,
            &mut activity,
            &presence,
            &mut hotkey,
            PillConfig {
                reduced_motion: true,
                ..PillConfig::default()
            },
            controls,
            false,
        );
        (result, renderer)
    });
    sender.send(HostControl::SetPushToTalk(true)).unwrap();
    thread::sleep(Duration::from_millis(60));
    sender.send(HostControl::SetPushToTalk(false)).unwrap();
    thread::sleep(Duration::from_millis(60));
    sender
        .send(HostControl::SubmitText("Echo, open my inbox".into()))
        .unwrap();
    thread::sleep(Duration::from_millis(150));
    sender
        .send(HostControl::SubmitText("confirm".into()))
        .unwrap();
    thread::sleep(Duration::from_millis(650));
    assert_eq!(port.run_count(), 1);
    port.finish();
    thread::sleep(Duration::from_millis(400));
    sender.send(HostControl::Quit).unwrap();
    let (result, renderer) = worker.join().unwrap();
    result.unwrap();

    let states: Vec<PillState> = renderer.frames.iter().map(|frame| frame.state).collect();
    let thinking = states
        .iter()
        .position(|state| *state == PillState::Thinking);
    let acting = states.iter().position(|state| *state == PillState::Acting);
    let done_after_acting = acting.and_then(|acting| {
        states
            .iter()
            .enumerate()
            .skip(acting + 1)
            .find(|(_, state)| **state == PillState::Done)
            .map(|(index, _)| index)
    });
    assert!(thinking.is_some(), "{states:?}");
    assert!(acting.is_some(), "{states:?}");
    assert!(done_after_acting.is_some(), "{states:?}");
    assert!(thinking.unwrap() < acting.unwrap(), "{states:?}");
}

#[test]
fn panic_key_freezes_echo_and_says_what_it_does_not_do() {
    let port = Arc::new(FakePort::default());
    let core = Arc::new(HostCoreAdapter::with_desktop_agent(port.clone()).unwrap());
    let config = PipelineConfig {
        capture_mode: CaptureMode::PushToTalk,
        language: Language::English,
        barge_in: false,
        ..PipelineConfig::default()
    };
    let host = VoiceHost::with_core(
        config,
        Arc::new(HoldInput),
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        core,
        Arc::new(MockTtsProvider::default()),
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();
    let (sender, controls) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        let mut renderer = TestRenderer::default();
        let mut activity = FixedActivity::new(notifications_core::PolicyState::Normal);
        let presence = FixedPresence(SystemPresence::Available);
        let mut hotkey = NoopHotkey;
        let result = run_host(
            host,
            &mut renderer,
            &mut activity,
            &presence,
            &mut hotkey,
            PillConfig {
                reduced_motion: true,
                ..PillConfig::default()
            },
            controls,
            false,
        );
        (result, renderer)
    });
    sender.send(HostControl::FreezeEcho).unwrap();
    thread::sleep(Duration::from_millis(250));
    sender.send(HostControl::Quit).unwrap();
    let (result, renderer) = worker.join().unwrap();
    result.unwrap();
    assert!(port.calls().contains(&"freeze".to_string()), "{:?}", port.calls());
    let notices: Vec<String> = renderer
        .frames
        .iter()
        .filter_map(|frame| frame.notice.clone())
        .collect();
    let expected = "Echo stopped. Actions are frozen. It does not close apps or undo clicks already done.";
    assert!(
        notices.iter().any(|notice| notice == expected),
        "panic stop notice is shown: {notices:?}"
    );
}

#[test]
fn game_mode_waits_for_echo_then_stops_engine_unloads_and_pauses() {
    let port = Arc::new(FakePort::default());
    let bridge = Arc::new(FakeBridge::default());
    let mut core = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    core.use_monitor_source(bridge.clone());
    start_confirmed_task(&core);

    let refused = handle(&core, 10, "game mode on");
    assert!(refused.contains("still working"), "{refused}");
    assert!(!core.game_mode());
    assert!(bridge.engine_calls.lock().unwrap().is_empty());
    assert!(!port.calls().iter().any(|call| call == "freeze"));
    assert!(!port.calls().iter().any(|call| call == "stop"));

    port.finish();
    let answer = handle(&core, 11, "Jarvis, game mode on please");
    assert!(answer.contains("Game mode on"), "{answer}");
    assert!(answer.contains("unloaded"), "{answer}");
    assert!(answer.contains("engine is stopped"), "{answer}");
    assert!(answer.contains("Echo is paused"), "{answer}");
    assert!(core.game_mode());
    assert_eq!(*bridge.engine_calls.lock().unwrap(), vec!["stop"]);
    assert!(port.calls().iter().any(|call| call == "freeze"));
    let notice = core.take_pill_notice().expect("game mode pill notice");
    assert!(notice.contains("Game mode on"), "{notice}");
    assert!(notice.contains("engine stopped"), "{notice}");
    assert!(notice.contains("Echo paused"), "{notice}");

    let off = handle(&core, 12, "game mode off");
    assert!(off.contains("Game mode off"), "{off}");
    assert!(off.contains("saved settings"), "{off}");
    assert!(!core.game_mode());
    assert_eq!(*bridge.engine_calls.lock().unwrap(), vec!["stop", "start"]);
    assert!(port.calls().iter().any(|call| call == "resume"));
    let notice = core.take_pill_notice().expect("game mode off pill notice");
    assert!(notice.contains("Game mode off"), "{notice}");
    assert!(notice.contains("engine starting"), "{notice}");
}

#[test]
fn game_mode_says_why_when_echo_cannot_pause_or_resume() {
    let port = Arc::new(FakePort {
        fail_freeze: true,
        ..FakePort::default()
    });
    let bridge = Arc::new(FakeBridge::default());
    let mut core = HostCoreAdapter::with_desktop_agent(port).unwrap();
    core.use_monitor_source(bridge.clone());
    let on = handle(&core, 1, "game mode on");
    assert!(on.contains("Game mode on"), "{on}");
    assert!(on.contains("could not be paused"), "{on}");
    assert!(on.contains("Echo is not connected to a session"), "{on}");
    assert!(core.game_mode(), "the engine stopped, so game mode is on");
    let notice = core.take_pill_notice().expect("game mode on pill notice");
    assert!(notice.contains("Echo could not be paused"), "{notice}");

    let port = Arc::new(FakePort {
        fail_resume: true,
        ..FakePort::default()
    });
    let bridge = Arc::new(FakeBridge::default());
    let mut core = HostCoreAdapter::with_desktop_agent(port).unwrap();
    core.use_monitor_source(bridge.clone());
    let on = handle(&core, 1, "game mode on");
    assert!(on.contains("Game mode on"), "{on}");
    let _ = core.take_pill_notice();
    let off = handle(&core, 2, "game mode off");
    assert!(off.contains("Game mode off"), "{off}");
    assert!(off.contains("could not be resumed"), "{off}");
    assert!(off.contains("fake resume failed"), "{off}");
    assert!(!core.game_mode());
    assert_eq!(*bridge.engine_calls.lock().unwrap(), vec!["stop", "start"]);
    let notice = core.take_pill_notice().expect("game mode off pill notice");
    assert!(notice.contains("Echo could not be resumed"), "{notice}");
}

#[test]
fn game_mode_reports_engine_errors_and_stays_on_when_start_fails() {
    let port = Arc::new(FakePort::default());
    let bridge = Arc::new(FakeBridge::default());
    *bridge.fail_stop.lock().unwrap() = Some("The settings server is not answering.".into());
    let mut core = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    core.use_monitor_source(bridge.clone());
    let answer = handle(&core, 1, "game mode on");
    assert!(answer.contains("could not stop the engine"), "{answer}");
    assert!(!core.game_mode());
    assert!(!port.calls().iter().any(|call| call == "freeze"));

    *bridge.fail_stop.lock().unwrap() = None;
    let on = handle(&core, 2, "game mode on");
    assert!(on.contains("Game mode on"), "{on}");
    *bridge.fail_start.lock().unwrap() = Some("No model file was found.".into());
    let off = handle(&core, 3, "game mode off");
    assert!(off.contains("could not start the engine"), "{off}");
    assert!(off.contains("still on"), "{off}");
    assert!(core.game_mode(), "failed start leaves game mode on");
}

#[test]
fn long_echo_job_cards_are_saved_in_the_settings_folder_and_capped() {
    let dir = tempfile::tempdir().unwrap();
    let paths = jarvis_settings::settings::Paths::custom(
        dir.path().join("Jarvis/settings.json"),
        dir.path().join("Jarvis/models"),
        None,
    );
    let port = Arc::new(FakePort::default());
    let mut core = HostCoreAdapter::with_desktop_agent(port).unwrap();
    core.use_jarvis_paths(&paths);
    let task = DesktopTask {
        id: 41,
        title: "Filled a long form".into(),
        state: "done".into(),
        outcome: Some("completed".into()),
        notes: Vec::new(),
        job_card: Some(DesktopJobCard {
            actions: vec!["Clicked \"Name\"".into(), "Typed \"Nate\"".into()],
            undo: "available".into(),
            undo_note: "This clears the typed text.".into(),
        }),
    };
    for n in 0..12u64 {
        core.record_echo_job(&task, 1_000_000 + n);
    }
    let jobs = jarvis_settings::echo_jobs::load(&paths.echo_jobs);
    assert_eq!(jobs.len(), jarvis_settings::echo_jobs::MAX_JOBS);
    let last = jobs.last().unwrap();
    assert_eq!(last.title, "Filled a long form");
    assert_eq!(last.actions, vec!["Clicked \"Name\"", "Typed \"Nate\""]);
    assert_eq!(last.undo, "available");
    assert_eq!(last.undo_note, "This clears the typed text.");
    assert!(!last.undone);
    assert!(jobs[0].id < last.id);
}


fn run_freeze_host(port: Arc<FakePort>, controls: Vec<HostControl>) -> Vec<PillFrame> {
    let core = Arc::new(HostCoreAdapter::with_desktop_agent(port).unwrap());
    let config = PipelineConfig {
        capture_mode: CaptureMode::PushToTalk,
        language: Language::English,
        barge_in: false,
        ..PipelineConfig::default()
    };
    let host = VoiceHost::with_core(
        config,
        Arc::new(HoldInput),
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        core,
        Arc::new(MockTtsProvider::default()),
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        let mut renderer = TestRenderer::default();
        let mut activity = FixedActivity::new(notifications_core::PolicyState::Normal);
        let presence = FixedPresence(SystemPresence::Available);
        let mut hotkey = NoopHotkey;
        let result = run_host(
            host,
            &mut renderer,
            &mut activity,
            &presence,
            &mut hotkey,
            PillConfig {
                reduced_motion: true,
                ..PillConfig::default()
            },
            receiver,
            false,
        );
        (result, renderer)
    });
    for control in controls {
        sender.send(control).unwrap();
    }
    thread::sleep(Duration::from_millis(250));
    sender.send(HostControl::Quit).unwrap();
    let (result, renderer) = worker.join().unwrap();
    result.unwrap();
    renderer.frames
}

/// Scenario: panic key pressed twice stays safe and keeps the notice.
#[test]
fn panic_key_pressed_twice_is_safe() {
    let port = Arc::new(FakePort::default());
    let frames = run_freeze_host(
        port.clone(),
        vec![HostControl::FreezeEcho, HostControl::FreezeEcho],
    );
    let freeze_calls = port
        .calls()
        .iter()
        .filter(|call| call.as_str() == "freeze")
        .count();
    assert_eq!(freeze_calls, 2, "{:?}", port.calls());
    let expected = "Echo stopped. Actions are frozen. It does not close apps or undo clicks already done.";
    let notices: Vec<String> = frames
        .iter()
        .filter_map(|frame| frame.notice.clone())
        .collect();
    assert!(notices.iter().any(|notice| notice == expected), "{notices:?}");
}

/// Scenario: panic key while no Echo session is connected.
#[test]
fn panic_key_with_no_echo_session_says_there_is_nothing_to_freeze() {
    let port = Arc::new(FakePort {
        fail_freeze: true,
        ..FakePort::default()
    });
    let frames = run_freeze_host(port.clone(), vec![HostControl::FreezeEcho]);
    assert!(port.calls().contains(&"freeze".to_string()), "{:?}", port.calls());
    let notices: Vec<String> = frames
        .iter()
        .filter_map(|frame| frame.notice.clone())
        .collect();
    assert!(
        notices
            .iter()
            .any(|notice| notice == "Echo is not running, so there is nothing to freeze."),
        "{notices:?}"
    );
}

/// Scenario: "game mode off" when game mode was already off and the engine
/// fails to start must not claim game mode is still on.
#[test]
fn game_mode_off_engine_failure_when_already_off_does_not_say_still_on() {
    let port = Arc::new(FakePort::default());
    let bridge = Arc::new(FakeBridge::default());
    *bridge.fail_start.lock().unwrap() = Some("No model file was found.".into());
    let mut core = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
    core.use_monitor_source(bridge.clone());
    let answer = handle(&core, 1, "game mode off");
    assert!(answer.contains("could not start the engine"), "{answer}");
    assert!(answer.contains("Game mode is off"), "{answer}");
    assert!(!answer.contains("still on"), "{answer}");
    assert!(!core.game_mode());
    assert!(core.take_pill_notice().is_none());
    assert!(!port.calls().iter().any(|call| call == "resume"));
    assert_eq!(*bridge.engine_calls.lock().unwrap(), vec!["start"]);
}

#[test]
fn first_spoken_question_after_restart_never_starts_desktop_confirmation() {
    let port = Arc::new(FakePort::default());
    let leaked = "Read the input text and extract any relevant information or perform a task as requested. The user said 'Language: en\\nInput:\\nIn six times...' but no explicit action was given beyond stating language and an input snippet. I need to decide what task to run.";
    let (adapter, model) = adapter_with_model(
        port.clone(),
        vec![
            response("Ready."),
            desktop_agent_call(leaked),
            response("I did not catch the full question. Please say it again."),
            response("Madrid."),
        ],
    );

    // Fresh host: this is the very first spoken turn after a restart. The
    // synthetic speech was heard as "In six times." instead of a question.
    let reply = handle(&adapter, 1, "In six times.");

    assert_eq!(reply, "I did not catch the full question. Please say it again.");
    assert!(!reply.contains("Confirmation required"), "{reply}");
    assert!(!reply.contains("Read the input text"), "{reply}");
    assert!(!reply.contains("Language: en"), "{reply}");
    assert!(adapter.pending_confirmation_id().unwrap().is_none());
    assert!(port.calls().is_empty(), "{:?}", port.calls());
    assert_eq!(model.complete_count(), 3);
    assert!(model.last_request().unwrap().tools.is_empty());

    // A later turn is not blocked by a stale confirmation.
    let late = handle(&adapter, 2, "What is the capital of Spain?");
    assert_eq!(late, "Madrid.");
    assert!(adapter.pending_confirmation_id().unwrap().is_none());
}

#[test]
fn first_typed_question_after_restart_never_starts_desktop_confirmation() {
    let port = Arc::new(FakePort::default());
    let leaked = "Read the input text and extract any relevant information or perform a task as requested. The user said 'Language: en\\nInput:\\nIn six times...'";
    let (adapter, model) = adapter_with_model(
        port.clone(),
        vec![
            response("Ready."),
            desktop_agent_call(leaked),
            response("Paris."),
        ],
    );
    let adapter = Arc::new(adapter);
    let spoken = Arc::new(Mutex::new(Vec::new()));
    let tts = Arc::new(RecordingTts {
        seen: spoken.clone(),
        inner: MockTtsProvider::default(),
    });
    let host = VoiceHost::with_core(
        PipelineConfig::default(),
        Arc::new(FakeAudioInput::new(Vec::new(), Duration::ZERO)),
        Arc::new(MockAsrProvider::new("unused", Language::English)),
        adapter.clone(),
        tts,
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .unwrap();

    host.submit_text("What is the capital of France?", Language::English)
        .unwrap();
    until("the typed answer", || !spoken.lock().unwrap().is_empty());
    let said = spoken.lock().unwrap().join("\n");

    assert!(said.contains("Paris."), "{said}");
    assert!(!said.contains("Confirmation required"), "{said}");
    assert!(!said.contains("Read the input text"), "{said}");
    assert!(!said.contains("Language: en"), "{said}");
    assert!(adapter.pending_confirmation_id().unwrap().is_none());
    assert!(port.calls().is_empty(), "{:?}", port.calls());
    assert_eq!(model.complete_count(), 3);
}

#[test]
fn plain_question_while_confirmation_pending_clears_it() {
    for source in ["fake-voice", "text-input"] {
        let port = Arc::new(FakePort::default());
        let (adapter, model) = adapter_with_model(
            port.clone(),
            vec![response("Ready."), response("Paris.")],
        );
        let prompt = handle(&adapter, 1, "Echo, open my inbox");
        assert!(prompt.contains("Confirmation required"), "{source}: {prompt}");
        assert!(adapter.pending_confirmation_id().unwrap().is_some());

        let mut said = Transcription::new(
            2,
            "What is the capital of France?".into(),
            Language::English,
            source.into(),
        );
        said.is_final = true;
        said.detected_language = Some(Language::English);
        let event = VoiceInputEvent::TranscriptionFinal {
            contract_version: VOICE_CONTRACT_VERSION.into(),
            transcription: said,
        };
        let answer = directive_text(
            adapter
                .handle_event(&event, &CancellationToken::new())
                .unwrap(),
        );
        assert_eq!(answer, "Paris.", "{source}");
        assert!(adapter.pending_confirmation_id().unwrap().is_none(), "{source}");
        assert!(port.calls().is_empty(), "{source}: {:?}", port.calls());
        assert_eq!(model.complete_count(), 2, "{source}");
    }
}

#[test]
fn yes_and_deny_still_work_with_a_real_confirmation_pending() {
    for (answer, expected, runs) in [("yes", "accepted", 1), ("no", "denied", 0)] {
        let port = Arc::new(FakePort::default());
        let adapter = HostCoreAdapter::with_desktop_agent(port.clone()).unwrap();
        let prompt = handle(&adapter, 1, "Echo, open my inbox");
        assert!(prompt.contains("Confirmation required"), "{answer}: {prompt}");
        assert!(adapter.pending_confirmation_id().unwrap().is_some());

        let reply = handle(&adapter, 2, answer);
        assert!(reply.contains(expected), "{answer}: {reply}");
        assert!(adapter.pending_confirmation_id().unwrap().is_none(), "{answer}");
        assert_eq!(port.run_count(), runs, "{answer}: {:?}", port.calls());
    }
}
