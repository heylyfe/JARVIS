mod common;

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use common::{model_spec, TestDir};
use jarvis_core::{
    adapters::{
        mock::{MockMonitorPort, MockSearchPort, RecordingLauncher},
        EchoPort, EchoReceipt, LaunchReceipt, SearchResult,
    },
    model::{mock::ScriptedProvider, parse_model_intent},
    tools::ToolAdapters,
    ActionJournal, CancelToken, CoreError, EchoControl, FullAccessSettings, JarvisCore, ModelRole,
    TurnResult, TurnStatus, VerificationStatus,
};
use serde_json::{json, Value};

#[derive(Default)]
struct FakeEcho {
    tasks: Arc<Mutex<Vec<String>>>,
    starts: Arc<AtomicUsize>,
    not_running: bool,
    can_start: bool,
    outcome: Option<String>,
}

impl FakeEcho {
    fn available() -> Self {
        Self {
            can_start: true,
            ..Self::default()
        }
    }

    fn not_running() -> Self {
        Self {
            not_running: true,
            can_start: true,
            ..Self::default()
        }
    }

    fn handles(&self) -> (Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
        (Arc::clone(&self.tasks), Arc::clone(&self.starts))
    }
}

impl EchoPort for FakeEcho {
    fn run_task(&self, task: &str, cancel: &CancelToken) -> jarvis_core::Result<EchoReceipt> {
        cancel.check()?;
        self.tasks.lock().unwrap().push(task.to_string());
        cancel.check()?;
        if self.not_running {
            return Err(CoreError::EchoNotRunning("Echo is not running".to_string()));
        }
        Ok(EchoReceipt {
            task_id: "7".to_string(),
            outcome: self.outcome.clone(),
            synthetic: true,
        })
    }

    fn start(&self, cancel: &CancelToken) -> jarvis_core::Result<LaunchReceipt> {
        cancel.check()?;
        self.starts.fetch_add(1, Ordering::SeqCst);
        Ok(LaunchReceipt {
            detail: "Synthetic Echo start".to_string(),
            synthetic: true,
        })
    }

    fn can_start(&self) -> bool {
        self.can_start
    }

    fn is_synthetic(&self) -> bool {
        true
    }
}

fn core_with_echo(echo: FakeEcho) -> (JarvisCore, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    let (tasks, starts) = echo.handles();
    let adapters = ToolAdapters::default().with_echo(Arc::new(echo));
    let core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();
    (core, tasks, starts)
}

fn confirm(core: &mut JarvisCore, turn: &TurnResult) -> TurnResult {
    let id = turn.pending.as_ref().unwrap().id().to_string();
    core.confirm(&id, &CancelToken::new()).unwrap()
}

#[test]
fn fake_control_port_handoff_uses_guide_token_and_logs_handed_to_echo() {
    let root = TestDir::new("echo-wire");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let endpoint = root.path().join("control-8765.json");
    fs::write(
        &endpoint,
        json!({ "port": port, "token": "fake-test-token" }).to_string(),
    )
    .unwrap();
    listener.set_nonblocking(true).unwrap();
    let control = EchoControl::new(endpoint, None, Duration::from_millis(500)).unwrap();
    let adapters = ToolAdapters::default().with_echo(Arc::new(control));
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();

    let pending = core
        .handle_text("open my inbox", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(pending.response.contains("I'll ask Echo"));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );

    listener.set_nonblocking(false).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .take(64 * 1024)
            .read_line(&mut line)
            .unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        let reply = json!({ "value": { "task_id": 7, "outcome": null } });
        stream
            .write_all((reply.to_string() + "\n").as_bytes())
            .unwrap();
        request
    });

    let turn = confirm(&mut core, &pending);
    assert_eq!(turn.status, TurnStatus::Completed);
    assert!(turn.response.contains("handed to Echo"));
    let execution = turn.execution.as_ref().unwrap();
    assert_eq!(execution.tool, "screen_task");
    assert_eq!(
        execution.verification.status,
        VerificationStatus::Unverified
    );

    let sent = server.join().unwrap();
    assert_eq!(sent["op"], "run_task");
    assert_eq!(sent["text"], "open my inbox");
    assert_eq!(sent["mode"], "guide");
    assert_eq!(sent["token"], "fake-test-token");
    assert_eq!(sent.as_object().unwrap().len(), 4);
    assert!(sent.get("drive").is_none());

    let log = core
        .handle_text("what did you just do", &CancelToken::new())
        .unwrap()
        .response;
    assert!(log.contains("handed to Echo"), "{log}");
}

#[test]
fn string_task_ids_are_accepted_like_workspaces() {
    let root = TestDir::new("echo-string-id");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = root.path().join("control-8765.json");
    fs::write(
        &endpoint,
        json!({
            "port": listener.local_addr().unwrap().port(),
            "token": "fake-test-token"
        })
        .to_string(),
    )
    .unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        stream
            .write_all(b"{\"value\":{\"id\":\"echo-7\"}}\n")
            .unwrap();
    });
    let control = EchoControl::new(endpoint, None, Duration::from_millis(500)).unwrap();

    let receipt = control
        .run_task("open my inbox", &CancelToken::new())
        .unwrap();

    assert_eq!(receipt.task_id, "echo-7");
    server.join().unwrap();
}

#[test]
fn not_running_offers_confirmed_start_without_automatic_retry() {
    let (mut core, tasks, starts) = core_with_echo(FakeEcho::not_running());
    let pending = core
        .handle_text("click the inbox", &CancelToken::new())
        .unwrap();
    let offer = confirm(&mut core, &pending);

    assert_eq!(offer.status, TurnStatus::ConfirmationRequired);
    assert!(offer.response.contains("Echo is not running"));
    assert!(offer.response.contains("per-user"));
    assert_eq!(
        offer.pending.as_ref().unwrap().call().unwrap().tool,
        "start_echo"
    );
    assert_eq!(tasks.lock().unwrap().len(), 1);
    assert_eq!(starts.load(Ordering::SeqCst), 0);

    let started = confirm(&mut core, &offer);
    assert_eq!(started.status, TurnStatus::Completed);
    assert!(started.response.contains("repeat the screen request"));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(tasks.lock().unwrap().len(), 1);
    let log = core.action_log();
    assert!(!log.contains("handed to Echo"), "{log}");
}

#[test]
fn risky_task_still_asks_in_full_access_and_preserves_echo_needs_input() {
    let root = TestDir::new("echo-full-access");
    let echo = FakeEcho {
        outcome: Some("needs_input".to_string()),
        ..FakeEcho::available()
    };
    let (tasks, _) = echo.handles();
    let adapters = ToolAdapters::default().with_echo(Arc::new(echo));
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .with_full_access_settings(
            FullAccessSettings::open(root.path().join("settings.json")).unwrap(),
        )
        .with_action_journal(ActionJournal::open(root.path().join("actions.jsonl")).unwrap())
        .build()
        .unwrap();
    core.request_full_access(&CancelToken::new()).unwrap();
    core.handle_text("I understand", &CancelToken::new())
        .unwrap();
    assert!(core.full_access_enabled());

    let pending = core
        .handle_text("fill this form", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(tasks.lock().unwrap().is_empty());

    let turn = confirm(&mut core, &pending);
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(tasks.lock().unwrap().len(), 1);
    assert!(turn.response.contains("Echo needs input before acting"));
    assert!(turn.response.contains("no screen action is claimed"));
    assert!(!turn.response.contains("screen task completed"));
}

#[test]
fn cancel_before_approval_never_reaches_echo() {
    let root = TestDir::new("echo-cancel");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = root.path().join("control-8765.json");
    fs::write(
        &endpoint,
        json!({
            "port": listener.local_addr().unwrap().port(),
            "token": "fake-test-token"
        })
        .to_string(),
    )
    .unwrap();
    listener.set_nonblocking(true).unwrap();
    let control = EchoControl::new(endpoint, None, Duration::from_millis(500)).unwrap();
    let adapters = ToolAdapters::default().with_echo(Arc::new(control));
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();
    let pending = core.handle_text("type hello", &CancelToken::new()).unwrap();
    let id = pending.pending.as_ref().unwrap().id().to_string();
    let cancel = CancelToken::new();
    cancel.cancel();

    assert!(matches!(
        core.confirm(&id, &cancel),
        Err(CoreError::Cancelled)
    ));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn literal_screen_task_intent_uses_confirmation_and_other_turns_stay_with_jarvis() {
    assert!(
        parse_model_intent(r#"{"type":"screen_task","task":"fill this form","mode":"drive"}"#)
            .is_err()
    );
    let echo = FakeEcho::available();
    let (tasks, _) = echo.handles();
    let adapters = ToolAdapters::default().with_echo(Arc::new(echo));
    let (provider, _) = ScriptedProvider::new(vec![
        r#"{"type":"screen_task","task":"fill this form"}"#.to_string(),
        r#"{"type":"response","text":"JARVIS answer"}"#.to_string(),
    ]);
    let mut builder = JarvisCore::builder().with_adapters(adapters);
    builder
        .register_model(
            model_spec("scripted", ModelRole::Core, 1024),
            Box::new(provider),
        )
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    let mut core = builder.build().unwrap();

    let pending = core
        .handle_text("please help with this", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    // The model wrote this task, so the owner must see it before saying yes.
    assert!(
        pending.response.contains("fill this form"),
        "{}",
        pending.response
    );
    assert!(tasks.lock().unwrap().is_empty());
    let handed = confirm(&mut core, &pending);
    assert!(handed.response.contains("handed to Echo"));
    assert_eq!(tasks.lock().unwrap().as_slice(), ["fill this form"]);

    let ordinary = core
        .handle_text("tell me a joke", &CancelToken::new())
        .unwrap();
    assert_eq!(ordinary.status, TurnStatus::Completed);
    assert!(ordinary.execution.is_none());
    assert!(ordinary.response.contains("JARVIS answer"));
    assert_eq!(tasks.lock().unwrap().len(), 1);
}

#[test]
fn ordinary_search_does_not_go_to_echo() {
    let echo = FakeEcho::available();
    let (tasks, _) = echo.handles();
    let search = MockSearchPort::new(vec![SearchResult {
        id: "synthetic:report".to_string(),
        title: "Synthetic report".to_string(),
        subtitle: "Fixture".to_string(),
        path: None,
        synthetic: true,
    }]);
    let adapters = ToolAdapters::new(
        Arc::new(search),
        Arc::new(MockMonitorPort),
        Arc::new(RecordingLauncher::default()),
    )
    .with_echo(Arc::new(echo));
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();

    let turn = core
        .handle_text("find report", &CancelToken::new())
        .unwrap();

    assert_eq!(turn.execution.unwrap().tool, "search");
    assert!(tasks.lock().unwrap().is_empty());
}
