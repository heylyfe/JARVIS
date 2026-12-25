use desktop_agent::session::{Session, SessionHandle};
use desktop_agent::{EchoSettings, Planner};
use freefall_client_core::fakes::{self, FakeConfirmer};
use freefall_client_core::privacy::{CaptureScope, TargetBinding};
use freefall_client_core::protocol::Mode;
use freefall_client_core::transport::mem_pair;
use freefall_client_core::{Client, ClientConfig};
use jarvis_core::{CancelToken, CoreError, Result as CoreResult};
use jarvis_host::{DesktopAgentPort, DesktopTask, HostCoreAdapter};
use lyfe_voice::contract::{Language, Transcription, VoiceInputEvent, VOICE_CONTRACT_VERSION};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::CancellationToken;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const APP: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};

struct RiskyPlanner;

impl Planner for RiskyPlanner {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        Ok("press alt+f4".into())
    }
}

struct LocalPort {
    handle: SessionHandle,
}

impl DesktopAgentPort for LocalPort {
    fn run_task(&self, task: &str, cancel: &CancelToken) -> CoreResult<DesktopTask> {
        cancel.check()?;
        let value = self
            .handle
            .run_task(task, desktop_agent::Mode::Guide)
            .map_err(CoreError::ToolFailed)?;
        DesktopTask::from_value(&value)
    }

    fn task_status(&self, id: u64, cancel: &CancelToken) -> CoreResult<DesktopTask> {
        cancel.check()?;
        let value = self
            .handle
            .task_status(id)
            .ok_or_else(|| CoreError::ToolFailed("unknown task".into()))?;
        DesktopTask::from_value(&value)
    }

    fn stop(&self, cancel: &CancelToken) -> CoreResult<()> {
        cancel.check()?;
        self.handle.stop().map_err(CoreError::ToolFailed)?;
        Ok(())
    }

    fn is_synthetic(&self) -> bool {
        true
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

fn voice(adapter: &HostCoreAdapter, id: u64, text: &str) -> String {
    let directive = adapter
        .handle_event(&transcription(id, text), &CancellationToken::new())
        .unwrap();
    let CoreDirective::Speak(request) = directive else {
        panic!("expected speech");
    };
    request.text
}

#[test]
fn voice_confirmed_risky_line_still_asks_and_is_never_auto_approved() {
    let (client_transport, brain_transport) = mem_pair();
    let handle = SessionHandle::new();
    let brain_handle = handle.clone();
    let brain = thread::spawn(move || {
        Session::with_handle(
            brain_transport,
            Box::new(RiskyPlanner),
            EchoSettings::default(),
            None,
            brain_handle,
        )
        .run()
    });
    let (backends, handles) = fakes::backends(Some(APP));
    let mut config = ClientConfig::new("fake-echo-client");
    config.mode = Mode::Guide;
    config.scope = CaptureScope::Private {
        display: 1,
        binding: APP,
        name: "FixtureApp".into(),
    };
    let mut client = Client::new(config, client_transport, backends);
    client.set_confirmer(Box::new(FakeConfirmer::default()));
    client.start(Duration::from_secs(2)).unwrap();
    client.capture_once().unwrap();
    thread::sleep(Duration::from_millis(80));

    let adapter = HostCoreAdapter::with_desktop_agent(Arc::new(LocalPort {
        handle: handle.clone(),
    }))
    .unwrap();
    let prompt = voice(&adapter, 1, "Echo, close this");
    assert!(prompt.contains("Confirmation required"), "{prompt}");
    assert!(client.pending_confirms().is_empty());
    let accepted = voice(&adapter, 2, "confirm");
    assert!(accepted.contains("accepted"), "{accepted}");

    let deadline = Instant::now() + Duration::from_secs(3);
    while client.pending_confirms().is_empty() && Instant::now() < deadline {
        let _ = client.pump(Duration::from_millis(20)).unwrap();
    }
    let pending = client.pending_confirms();
    assert_eq!(pending.len(), 1, "log={:?}", client.log);
    assert!(client.confirms.is_empty(), "{:?}", client.confirms);
    assert!(handles.posted.borrow().is_empty());

    client
        .answer_confirm(&pending[0], false, "fake-user")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut final_task = None;
    while Instant::now() < deadline {
        let _ = client.pump(Duration::from_millis(20)).unwrap();
        if let Some(task) = adapter.poll_desktop_task().unwrap() {
            if !task.is_running() {
                final_task = Some(task);
                break;
            }
        }
    }
    let final_task = final_task.expect("task did not finish after denial");
    assert_eq!(final_task.state, "done");
    assert_eq!(final_task.outcome.as_deref(), Some("needs_input"));
    assert!(client.confirms.iter().any(|(_, approved, _)| !approved));
    assert!(handles.posted.borrow().is_empty());
    drop(client);
    // The client may leave while the session sends its last label.
    let ended = brain.join().unwrap();
    assert!(
        ended.is_ok() || ended == Err("peer gone".into()),
        "{ended:?}"
    );
}
