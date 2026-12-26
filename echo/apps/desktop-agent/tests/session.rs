use desktop_agent::planner::{PlannerConfig, PlannerKind};
use desktop_agent::session::{self, Session, SessionHandle};
use desktop_agent::vision::VisionResolver;
use desktop_agent::{
    Brain, EchoSettings, LinesPlanner, LlamaServerPlanner, LocalState, PlanContext, Planner,
};
use freefall_client_core::disclosure;
use freefall_client_core::fakes::{self, FakeConfirmer, FakeHandles};
use freefall_client_core::overlay::{Ink, Overlay};
use freefall_client_core::privacy::{AxNode, CaptureScope, TargetBinding};
use freefall_client_core::protocol::{BrainEvent, Mode};
use freefall_client_core::safety::{ConfirmAnswer, Decision, UserEvent, UserEventKind};
use freefall_client_core::transport::{mem_pair, MemTransport, WsTransport};
use freefall_client_core::{Client, ClientConfig};
use jarvis_pill::{EchoEvent, EchoMode};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const APP: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};

struct ScriptedPlanner {
    replies: VecDeque<Result<String, String>>,
    contexts: Arc<Mutex<Vec<PlanContext>>>,
}

impl ScriptedPlanner {
    fn new(replies: Vec<Result<String, String>>) -> (Self, Arc<Mutex<Vec<PlanContext>>>) {
        let contexts = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                replies: replies.into(),
                contexts: contexts.clone(),
            },
            contexts,
        )
    }

    fn next(&mut self) -> Result<String, String> {
        self.replies
            .pop_front()
            .unwrap_or_else(|| Err("no scripted planner reply".into()))
    }
}

impl Planner for ScriptedPlanner {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        self.next()
    }

    fn plan_with_context(&mut self, _task: &str, context: &PlanContext) -> Result<String, String> {
        self.contexts.lock().unwrap().push(context.clone());
        self.next()
    }
}

struct CountingPlanner(Arc<AtomicUsize>);

impl Planner for CountingPlanner {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok("done \"model\"".into())
    }
}

struct SlowPlanner;

impl Planner for SlowPlanner {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        std::thread::sleep(Duration::from_millis(80));
        Err("planner timed out".into())
    }
}

struct StaticVision(Option<(i64, i64)>);

impl VisionResolver for StaticVision {
    fn locate(
        &mut self,
        _target: &str,
        _context: &PlanContext,
    ) -> Result<Option<(i64, i64)>, String> {
        Ok(self.0)
    }
}

type Release = Arc<(Mutex<bool>, Condvar)>;

fn sse_event(content: &str) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices": [{"delta": {"content": content}}]})
    )
}

fn read_http_request(stream: &TcpStream) -> String {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut head = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(!line.is_empty(), "connection ended before headers");
        let done = line == "\r\n";
        head.push_str(&line);
        if done {
            break;
        }
        assert!(head.len() < 64 * 1024, "headers too large");
    }
    let content_length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).unwrap();
    format!("{head}{}", String::from_utf8_lossy(&body))
}

fn fake_sse_server(
    chunks: Vec<String>,
    pause_before: Option<(usize, Release)>,
) -> (String, Receiver<String>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (send, requests) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let request = read_http_request(&stream);
        send.send(request).unwrap();
        let body = chunks.concat();
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        if stream.write_all(headers.as_bytes()).is_err() {
            return;
        }
        for (index, chunk) in chunks.iter().enumerate() {
            if pause_before
                .as_ref()
                .is_some_and(|(pause, _)| *pause == index)
            {
                let (lock, changed) = &*pause_before.as_ref().unwrap().1;
                let mut released = lock.lock().unwrap();
                while !*released {
                    let (next, timeout) = changed
                        .wait_timeout(released, Duration::from_secs(4))
                        .unwrap();
                    released = next;
                    if timeout.timed_out() {
                        break;
                    }
                }
            }
            if stream.write_all(chunk.as_bytes()).is_err() {
                break;
            }
            let _ = stream.flush();
        }
    });
    (format!("http://{address}"), requests, handle)
}

fn release(gate: &Release) {
    let (lock, changed) = &**gate;
    *lock.lock().unwrap() = true;
    changed.notify_all();
}

#[derive(Default, Clone)]
struct RecordingOverlay {
    drawn: Rc<RefCell<Vec<String>>>,
}

impl Overlay for RecordingOverlay {
    fn supports_draw(&self) -> bool {
        true
    }

    fn draw(&mut self, ink: Ink) -> Result<(), String> {
        self.drawn
            .borrow_mut()
            .push(format!("{} {}", ink.shape, ink.args));
        Ok(())
    }

    fn label(&mut self, _label: &str, _detail: Option<&str>) {}
    fn fly_to(&mut self, _x: f64, _y: f64) -> Duration {
        Duration::ZERO
    }
    fn say(&mut self, _text: &str) {}
    fn finish(&mut self, _ok: bool) {}
}

struct BlockingPlanner {
    started: Arc<AtomicBool>,
    release: Release,
}

impl BlockingPlanner {
    fn new() -> (Self, Arc<AtomicBool>, Release) {
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        (
            Self {
                started: started.clone(),
                release: release.clone(),
            },
            started,
            release,
        )
    }

    fn wait(&self) -> Result<String, String> {
        self.started.store(true, Ordering::SeqCst);
        let (lock, changed) = &*self.release;
        let mut released = lock.lock().unwrap();
        while !*released {
            released = changed.wait(released).unwrap();
        }
        Ok("press ctrl+t\ndone \"late reply\"".into())
    }
}

impl Planner for BlockingPlanner {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        self.wait()
    }

    fn plan_with_context(&mut self, _task: &str, _context: &PlanContext) -> Result<String, String> {
        self.wait()
    }
}

struct GatedPlanner {
    stage: usize,
    started: Arc<AtomicBool>,
    release: Release,
}

impl GatedPlanner {
    fn new() -> (Self, Arc<AtomicBool>, Release) {
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        (
            Self {
                stage: 0,
                started: started.clone(),
                release: release.clone(),
            },
            started,
            release,
        )
    }

    fn next(&mut self) -> Result<String, String> {
        self.stage += 1;
        match self.stage {
            1 => Ok("type \"one\"".into()),
            2 => {
                self.started.store(true, Ordering::SeqCst);
                let (lock, changed) = &*self.release;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = changed.wait(released).unwrap();
                }
                Ok("type \"one\"".into())
            }
            3 => Ok("type \"one\"".into()),
            _ => Ok("done \"unexpected\"".into()),
        }
    }
}

impl Planner for GatedPlanner {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        self.next()
    }

    fn plan_with_context(&mut self, _task: &str, _context: &PlanContext) -> Result<String, String> {
        self.next()
    }
}

struct Harness {
    client: Option<Client<MemTransport>>,
    brain: Option<JoinHandle<Result<(), String>>>,
    handles: FakeHandles,
}

impl Harness {
    fn start(
        mode: Mode,
        planner: Box<dyn Planner>,
        settings: EchoSettings,
    ) -> Result<Self, String> {
        let (backends, handles) = fakes::backends(Some(APP));
        Self::start_backends(mode, planner, settings, backends, handles)
    }

    fn start_with_max_actions(
        mode: Mode,
        planner: Box<dyn Planner>,
        settings: EchoSettings,
        max_actions: usize,
    ) -> Result<(Self, SessionHandle), String> {
        let (backends, handles) = fakes::backends(Some(APP));
        let (client_transport, brain_transport) = mem_pair();
        let handle = SessionHandle::new();
        let brain_handle = handle.clone();
        let brain = std::thread::spawn(move || {
            Session::with_handle(brain_transport, planner, settings, None, brain_handle)
                .with_max_actions(max_actions)
                .run()
        });
        let mut config = ClientConfig::new("freefall-windows/0.3");
        config.mode = mode;
        config.drive_consent = mode == Mode::Drive;
        config.scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
        let mut client = Client::new(config, client_transport, backends);
        if let Err(error) = client.start(Duration::from_secs(2)) {
            drop(client);
            let _ = brain.join();
            return Err(error);
        }
        Ok((
            Self {
                client: Some(client),
                brain: Some(brain),
                handles,
            },
            handle,
        ))
    }

    fn start_observed(
        mode: Mode,
        planner: Box<dyn Planner>,
        settings: EchoSettings,
        handle: SessionHandle,
    ) -> Result<Self, String> {
        let (backends, handles) = fakes::backends(Some(APP));
        Self::start_backends_inner(
            mode,
            planner,
            None,
            settings,
            backends,
            handles,
            Some(handle),
            None,
        )
    }

    fn start_backends(
        mode: Mode,
        planner: Box<dyn Planner>,
        settings: EchoSettings,
        backends: freefall_client_core::backend::Backends,
        handles: FakeHandles,
    ) -> Result<Self, String> {
        Self::start_backends_inner(
            mode,
            planner,
            None,
            settings,
            backends,
            handles,
            None,
            None,
        )
    }

    fn start_vision(
        mode: Mode,
        planner: Box<dyn Planner>,
        vision: Box<dyn VisionResolver>,
        settings: EchoSettings,
    ) -> Result<Self, String> {
        let (backends, handles) = fakes::backends(Some(APP));
        Self::start_backends_inner(
            mode,
            planner,
            Some(vision),
            settings,
            backends,
            handles,
            None,
            None,
        )
    }

    fn start_local(
        mode: Mode,
        planner: Box<dyn Planner>,
        settings: EchoSettings,
        local: LocalState,
    ) -> Result<(Self, SessionHandle), String> {
        let (backends, handles) = fakes::backends(Some(APP));
        let (client_transport, brain_transport) = mem_pair();
        let handle = SessionHandle::with_local_state(local);
        let brain_handle = handle.clone();
        let brain = std::thread::spawn(move || {
            Session::with_handle(brain_transport, planner, settings, None, brain_handle).run()
        });
        let mut config = ClientConfig::new("freefall-windows/0.3");
        config.mode = mode;
        config.drive_consent = mode == Mode::Drive;
        config.scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
        let mut client = Client::new(config, client_transport, backends);
        if let Err(error) = client.start(Duration::from_secs(2)) {
            drop(client);
            let _ = brain.join();
            return Err(error);
        }
        Ok((
            Self {
                client: Some(client),
                brain: Some(brain),
                handles,
            },
            handle,
        ))
    }

    fn start_backends_inner(
        mode: Mode,
        planner: Box<dyn Planner>,
        vision: Option<Box<dyn VisionResolver>>,
        settings: EchoSettings,
        backends: freefall_client_core::backend::Backends,
        handles: FakeHandles,
        handle: Option<SessionHandle>,
        max_actions: Option<usize>,
    ) -> Result<Self, String> {
        let (client_transport, brain_transport) = mem_pair();
        let brain = std::thread::spawn(move || {
            let session = match handle {
                Some(handle) => {
                    Session::with_handle(brain_transport, planner, settings, None, handle)
                }
                None => {
                    Session::with_vision(brain_transport, planner, vision, settings, None)
                }
            };
            match max_actions {
                Some(max_actions) => session.with_max_actions(max_actions).run(),
                None => session.run(),
            }
        });
        let mut config = ClientConfig::new("freefall-windows/0.3");
        config.mode = mode;
        config.drive_consent = mode == Mode::Drive;
        config.scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
        let mut client = Client::new(config, client_transport, backends);
        if let Err(error) = client.start(Duration::from_secs(2)) {
            drop(client);
            let _ = brain.join();
            return Err(error);
        }
        Ok(Self {
            client: Some(client),
            brain: Some(brain),
            handles,
        })
    }

    fn client(&mut self) -> &mut Client<MemTransport> {
        self.client.as_mut().unwrap()
    }

    fn close(mut self) {
        self.client.take();
        if let Some(brain) = self.brain.take() {
            let _ = brain.join();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.client.take();
        if let Some(brain) = self.brain.take() {
            let _ = brain.join();
        }
    }
}

fn wait_for_state(harness: &mut Harness, states: &[&str]) -> Vec<BrainEvent> {
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut events = Vec::new();
    let mut last_capture = Instant::now() - Duration::from_secs(1);
    while Instant::now() < deadline {
        let event = harness
            .client()
            .pump(Duration::from_millis(40))
            .unwrap_or_else(|error| panic!("client pump failed: {error}"));
        if let Some(event) = event {
            let finished = match &event {
                BrainEvent::TaskUpdated(update) => states.contains(&update.state.as_str()),
                _ => false,
            };
            events.push(event);
            if finished {
                return events;
            }
        }
        if last_capture.elapsed() >= Duration::from_millis(40) {
            harness.client().capture_once().unwrap();
            last_capture = Instant::now();
        }
    }
    let results = harness.client().results.clone();
    let log = harness.client().log.clone();
    panic!("task did not reach {states:?}: events={events:?} results={results:?} log={log:?}");
}

fn run_task(harness: &mut Harness, text: &str, states: &[&str]) -> Vec<BrainEvent> {
    harness.client().capture_once().unwrap();
    harness.client().send_text(text).unwrap();
    wait_for_state(harness, states)
}

fn local_state(name: &str) -> (LocalState, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "desktop-agent-session-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    (LocalState::with_root(root.clone()), root)
}

fn wait_task_id(harness: &mut Harness, id: u64, state: &str) -> Vec<BrainEvent> {
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut events = Vec::new();
    while Instant::now() < deadline {
        if let Some(event) = harness.client().pump(Duration::from_millis(40)).unwrap() {
            let finished = matches!(&event, BrainEvent::TaskUpdated(update) if update.task_id == json!(id) && update.state == state);
            events.push(event);
            if finished {
                return events;
            }
        }
        harness.client().capture_once().unwrap();
    }
    let results = harness.client().results.clone();
    let log = harness.client().log.clone();
    panic!("task {id} did not reach {state}: events={events:?} results={results:?} log={log:?}");
}

fn save_macro(control: &mut Brain, id: u64, name: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut last = Value::Null;
    while Instant::now() < deadline {
        last = control.handle(&json!({"op": "save_macro", "id": id, "name": name}));
        if last["value"].is_object() {
            return last;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("macro was not saved: {last}");
}

fn wait_for_posted(harness: &mut Harness) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if !harness.handles.posted.borrow().is_empty() {
            return;
        }
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
        harness.client().capture_once().unwrap();
    }
    panic!("task did not post input: {:?}", harness.client().log);
}

fn posted_text(harness: &Harness) -> String {
    harness
        .handles
        .posted
        .borrow()
        .iter()
        .map(|(_, event)| event.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn drive_task_captures_and_executes_safe_lines() {
    let (planner, contexts) =
        ScriptedPlanner::new(vec![Ok("press ctrl+t\ndone \"opened a tab\"".into())]);
    let mut harness = Harness::start(
        Mode::Drive,
        Box::new(planner),
        EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        },
    )
    .unwrap();
    let events = run_task(&mut harness, "open my inbox", &["done"]);
    assert!(!harness.handles.posted.borrow().is_empty());
    assert!(harness.client().results.iter().all(|result| result.ok));
    assert!(harness
        .client()
        .labels
        .iter()
        .any(|label| label == "Echo is acting"));
    assert!(events
        .iter()
        .any(|event| matches!(event, BrainEvent::TaskUpdated(update) if update.state == "done")));
    let contexts = contexts.lock().unwrap();
    assert!(contexts[0]
        .frame_jpeg
        .as_ref()
        .is_some_and(|jpeg| !jpeg.is_empty()));
    assert!(contexts[0].elements.is_some());
    drop(contexts);
    harness.close();
}

#[test]
fn session_publishes_drive_indicator_events_heartbeat_and_disconnect() {
    let handle = SessionHandle::new();
    let events = handle.subscribe().unwrap();
    let (planner, _) = ScriptedPlanner::new(vec![Ok("press ctrl+t\ndone \"opened a tab\"".into())]);
    let mut harness = Harness::start_observed(
        Mode::Drive,
        Box::new(planner),
        EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        },
        handle,
    )
    .unwrap();
    run_task(&mut harness, "open my inbox", &["done"]);
    std::thread::sleep(Duration::from_millis(600));
    let seen = events.try_iter().collect::<Vec<_>>();
    assert!(seen.contains(&EchoEvent::Connected {
        mode: EchoMode::Drive
    }));
    assert!(seen.contains(&EchoEvent::Acting));
    assert!(seen.contains(&EchoEvent::Done));
    assert!(seen.contains(&EchoEvent::Heartbeat));

    harness.close();
    assert!(events
        .try_iter()
        .any(|event| event == EchoEvent::Disconnected));
}

#[test]
fn session_publishes_pointing_confirmation_wait_and_stop() {
    let handle = SessionHandle::new();
    let events = handle.subscribe().unwrap();
    let (planner, _) =
        ScriptedPlanner::new(vec![Ok("point 600 320 \"Inbox\"\npress alt+f4".into())]);
    let mut harness = Harness::start_observed(
        Mode::Guide,
        Box::new(planner),
        EchoSettings::default(),
        handle,
    )
    .unwrap();
    harness
        .client()
        .set_confirmer(Box::new(FakeConfirmer::default()));
    harness.client().capture_once().unwrap();
    harness.client().send_text("show my inbox").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while harness.client().pending_confirms().is_empty() && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    assert_eq!(harness.client().pending_confirms().len(), 1);
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        seen.extend(events.try_iter());
        if seen.contains(&EchoEvent::WaitingForYou) {
            break;
        }
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    assert!(seen.contains(&EchoEvent::Connected {
        mode: EchoMode::Guide
    }));
    assert!(seen.contains(&EchoEvent::Pointing));
    assert!(seen.contains(&EchoEvent::WaitingForYou));
    assert!(!seen.contains(&EchoEvent::Acting));

    harness.client().dismiss_task(&json!(1)).unwrap();
    wait_for_state(&mut harness, &["stopped"]);
    // The session publishes this just after the client hears of the stop.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut stopped = false;
    while !stopped && Instant::now() < deadline {
        stopped = events
            .recv_timeout(Duration::from_millis(20))
            .is_ok_and(|event| event == EchoEvent::Stopped);
    }
    assert!(stopped);
    harness.close();
    assert!(events
        .try_iter()
        .any(|event| event == EchoEvent::Disconnected));
}

#[test]
fn a_fresh_frame_and_results_start_a_bounded_second_turn() {
    let (planner, contexts) = ScriptedPlanner::new(vec![
        Ok("press ctrl+t".into()),
        Ok("done \"finished\"".into()),
    ]);
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    run_task(&mut harness, "open a tab", &["done"]);
    let contexts = contexts.lock().unwrap();
    assert_eq!(contexts.len(), 2, "{contexts:?}");
    assert_eq!(contexts[1].turn, 2);
    assert!(!contexts[1].history.is_empty());
    drop(contexts);
    assert!(!harness.handles.posted.borrow().is_empty());
    harness.close();
}

/// Runs a task on a screen on which nothing moves.
fn run_on_a_still_screen(replies: &[&str]) -> (Harness, Arc<Mutex<Vec<PlanContext>>>, Asked) {
    run_on_screen(replies, false)
}

fn run_on_a_moving_screen(
    replies: &[&str],
) -> (Harness, Arc<Mutex<Vec<PlanContext>>>, Asked) {
    run_on_screen(replies, true)
}

fn run_on_screen(
    replies: &[&str],
    moving: bool,
) -> (Harness, Arc<Mutex<Vec<PlanContext>>>, Asked) {
    let replies = replies.iter().map(|line| Ok(line.to_string())).collect();
    let (planner, contexts) = ScriptedPlanner::new(replies);
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    let changes = std::iter::repeat_n(
        if moving {
            vec![0, 0, 400, 300]
        } else {
            Vec::new()
        },
        1000,
    );
    harness.handles.changes.borrow_mut().extend(changes);
    let confirmer = FakeConfirmer::default();
    let denied = Some(ConfirmAnswer::Denied);
    confirmer.script.borrow_mut().push(denied);
    let asked = confirmer.asked.clone();
    harness.client().set_confirmer(Box::new(confirmer));
    (harness, contexts, asked)
}

type Asked = Rc<RefCell<Vec<(String, f64)>>>;

#[test]
fn a_late_step_of_a_long_task_still_asks_before_a_risk() {
    let (mut harness, contexts, asked) = run_on_a_moving_screen(&[
        "press tab",
        "press down",
        "press up",
        "press left",
        "press right",
        "press pageup",
        "press pagedown",
        "press alt+f4",
        "press f5",
    ]);
    run_task(&mut harness, "look around, then close this", &["done"]);
    assert_eq!(contexts.lock().unwrap().len(), 8, "it goes on after six");
    assert!(asked.borrow()[0].0.contains("alt+f4"));
    let posted = format!("{:?}", harness.handles.posted.borrow());
    assert!(!posted.to_lowercase().contains("alt"), "{posted}");
    harness.close();
}

#[test]
fn the_same_step_without_any_effect_is_given_up() {
    let (mut harness, contexts, _) = run_on_a_still_screen(&["press tab"; 9]);
    run_task(&mut harness, "press the button", &["done"]);
    assert_eq!(contexts.lock().unwrap().len(), 3);
    let said = harness.client().said.join(" ");
    assert!(said.contains("nothing changed"), "{said}");
    harness.close();
}

#[test]
fn waiting_ends_as_soon_as_the_screen_changes() {
    let (mut harness, contexts, _) = run_on_a_still_screen(&["wait 10000", "say \"It is there.\""]);
    harness.client().capture_once().unwrap();
    harness.client().send_text("watch what happens").unwrap();
    let started = Instant::now();
    let look = |harness: &mut Harness| {
        while harness
            .client()
            .pump(Duration::from_millis(5))
            .unwrap()
            .is_some()
        {}
        harness.client().capture_once().unwrap();
        std::thread::sleep(Duration::from_millis(10));
    };
    while started.elapsed() < Duration::from_millis(500) {
        look(&mut harness);
    }
    assert_eq!(contexts.lock().unwrap().len(), 1, "a caret is no change");
    harness.handles.changes.borrow_mut()[0] = vec![0, 0, 400, 300];
    // The model needs the user now, so the task ends there.
    wait_for_state(&mut harness, &["done"]);
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(contexts.lock().unwrap().len(), 2);
    assert!(harness.handles.posted.borrow().is_empty());
    harness.close();
}

#[test]
fn uia_element_click_and_type_use_the_fake_accessibility_backend() {
    let (backends, handles) = fakes::backends(Some(APP));
    handles.tree.borrow_mut().push(AxNode {
        role: "button".into(),
        title: Some("Inbox".into()),
        enabled: true,
        owner: Some(APP),
        rect: [600, 300, 100, 40],
        ..Default::default()
    });
    handles.tree.borrow_mut().push(AxNode {
        role: "field".into(),
        title: Some("Search".into()),
        enabled: true,
        owner: Some(APP),
        rect: [540, 360, 240, 40],
        ..Default::default()
    });
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "press #1\ntype #2 \"hello\"\ndone \"filled\"".into(),
    )]);
    let mut harness = Harness::start_backends(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        backends,
        handles,
    )
    .unwrap();
    let events = run_task(&mut harness, "open my inbox", &["done"]);
    let acted = harness.handles.acted.borrow().clone();
    let results = harness.client().results.clone();
    let said = harness.client().said.clone();
    let log = harness.client().log.clone();
    assert_eq!(
        acted.len(),
        2,
        "acted={acted:?} events={events:?} results={results:?} said={said:?} log={log:?}"
    );
    assert!(harness.handles.posted.borrow().is_empty());
    harness.close();
}

#[test]
fn vision_fallback_success_executes_the_resolved_click() {
    let (planner, _) =
        ScriptedPlanner::new(vec![Ok("click @\"Canvas inbox\"\ndone \"opened\"".into())]);
    let mut harness = Harness::start_vision(
        Mode::Background,
        Box::new(planner),
        Box::new(StaticVision(Some((600, 320)))),
        EchoSettings::default(),
    )
    .unwrap();
    run_task(&mut harness, "open my inbox", &["done"]);
    assert!(!harness.handles.posted.borrow().is_empty());
    assert!(harness.client().results.iter().all(|result| result.ok));
    harness.close();
}

#[test]
fn vision_fallback_miss_posts_no_input() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok("click @\"Missing canvas control\"".into())]);
    let mut harness = Harness::start_vision(
        Mode::Background,
        Box::new(planner),
        Box::new(StaticVision(None)),
        EchoSettings::default(),
    )
    .unwrap();
    run_task(&mut harness, "open my inbox", &["done"]);
    assert!(harness.handles.posted.borrow().is_empty());
    assert!(harness
        .client()
        .said
        .iter()
        .any(|text| text.contains("could not resolve")));
    harness.close();
}

#[test]
fn risky_line_asks_and_denial_never_posts_input() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok("press alt+f4".into())]);
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    let confirmer = FakeConfirmer::default();
    confirmer
        .script
        .borrow_mut()
        .push(Some(ConfirmAnswer::Denied));
    let asked = confirmer.asked.clone();
    harness.client().set_confirmer(Box::new(confirmer));
    run_task(&mut harness, "close this", &["done"]);
    assert_eq!(asked.borrow().len(), 1);
    assert!(asked.borrow()[0].0.contains("alt+f4"));
    assert!(harness.handles.posted.borrow().is_empty());
    assert!(harness
        .client()
        .confirms
        .iter()
        .any(|(_, approved, _)| !approved));
    harness.close();
}

#[test]
fn confirmation_executes_only_after_an_explicit_approval() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok("press alt+f4".into())]);
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    harness
        .client()
        .set_confirmer(Box::new(FakeConfirmer::default()));
    harness.client().capture_once().unwrap();
    harness.client().send_text("close this").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while harness.client().pending_confirms().is_empty() && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    let pending = harness.client().pending_confirms();
    assert_eq!(pending.len(), 1);
    assert!(harness.handles.posted.borrow().is_empty());
    harness
        .client()
        .answer_confirm(&pending[0], true, "test")
        .unwrap();
    wait_for_state(&mut harness, &["done"]);
    assert!(!harness.handles.posted.borrow().is_empty());
    assert!(harness
        .client()
        .confirms
        .iter()
        .any(|(_, approved, _)| *approved));
    harness.close();
}

#[test]
fn planner_timeout_finishes_without_executing() {
    let mut harness = Harness::start(
        Mode::Background,
        Box::new(SlowPlanner),
        EchoSettings::default(),
    )
    .unwrap();
    run_task(&mut harness, "do something", &["done"]);
    assert!(harness
        .client()
        .said
        .iter()
        .any(|text| text.contains("timed out")));
    assert!(harness.handles.posted.borrow().is_empty());
    harness.close();
}

#[test]
fn escape_twice_is_a_kill_hotkey_even_while_planning() {
    let (planner, started, release) = BlockingPlanner::new();
    let mut harness =
        Harness::start(Mode::Guide, Box::new(planner), EchoSettings::default()).unwrap();
    harness.client().capture_once().unwrap();
    harness.client().send_text("open my inbox").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !started.load(Ordering::SeqCst) && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    assert!(started.load(Ordering::SeqCst));
    let escape = |t| UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    };
    assert_eq!(
        harness.client().on_user_event(escape(1.0)).unwrap(),
        Decision::Ignore
    );
    assert_eq!(
        harness.client().on_user_event(escape(1.2)).unwrap(),
        Decision::KillAll
    );
    wait_for_state(&mut harness, &["stopped"]);
    let (lock, changed) = &*release;
    *lock.lock().unwrap() = true;
    changed.notify_all();
    harness.close();
}

#[test]
fn freeze_stops_actions_at_once_and_refuses_work_until_resumed() {
    let handle = SessionHandle::new();
    let events = handle.subscribe().unwrap();
    let (planner, started, gate) = BlockingPlanner::new();
    let mut harness = Harness::start_observed(
        Mode::Drive,
        Box::new(planner),
        EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        },
        handle.clone(),
    )
    .unwrap();
    harness.client().capture_once().unwrap();
    harness.client().send_text("open my inbox").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !started.load(Ordering::SeqCst) && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    assert!(started.load(Ordering::SeqCst));

    handle.freeze().unwrap();
    wait_for_state(&mut harness, &["paused"]);
    let mut frozen_seen = false;
    let deadline = Instant::now() + Duration::from_secs(2);
    while !frozen_seen && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
        frozen_seen = events.try_iter().any(|event| event == EchoEvent::Frozen);
    }
    assert!(frozen_seen, "the frozen indicator event is published");
    assert!(harness.client().labels.iter().any(|label| label == "Paused"));
    assert!(harness.handles.posted.borrow().is_empty());

    let refused = handle.run_task("open settings", desktop_agent::Mode::Drive).unwrap_err();
    assert!(refused.contains("frozen"), "{refused}");

    // The canceled planner's late reply must not run anything while frozen.
    release(&gate);
    std::thread::sleep(Duration::from_millis(120));
    let _ = harness.client().pump(Duration::from_millis(40)).unwrap();
    assert!(harness.handles.posted.borrow().is_empty());

    handle.resume().unwrap();
    let mut resumed_seen = false;
    let deadline = Instant::now() + Duration::from_secs(2);
    while !resumed_seen && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
        resumed_seen = events.try_iter().any(|event| event == EchoEvent::Resumed);
    }
    assert!(resumed_seen, "the resumed indicator event is published");
    harness.close();
}

#[test]
fn cancel_interrupts_a_blocked_planner_and_ignores_its_late_reply() {
    let (planner, started, release) = BlockingPlanner::new();
    let mut harness = Harness::start(
        Mode::Drive,
        Box::new(planner),
        EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        },
    )
    .unwrap();
    harness.client().capture_once().unwrap();
    harness.client().send_text("open my inbox").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !started.load(Ordering::SeqCst) && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    assert!(started.load(Ordering::SeqCst));
    let before = Instant::now();
    harness.client().dismiss_task(&json!(1)).unwrap();
    wait_for_state(&mut harness, &["stopped"]);
    assert!(before.elapsed() < Duration::from_secs(1));
    assert!(harness.handles.posted.borrow().is_empty());
    let (lock, changed) = &*release;
    *lock.lock().unwrap() = true;
    changed.notify_all();
    std::thread::sleep(Duration::from_millis(100));
    assert!(harness.handles.posted.borrow().is_empty());
    harness.close();
}

#[test]
fn streamed_first_line_executes_before_the_reply_finishes() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let chunks = vec![
        sse_event("press ctrl+t\n"),
        format!("{}data: [DONE]\n\n", sse_event("done \"finished\"\n")),
    ];
    let (url, _requests, server) = fake_sse_server(chunks, Some((1, gate.clone())));
    let planner = LlamaServerPlanner::new(&url, "test-model").unwrap();
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    harness.client().capture_once().unwrap();
    harness.client().send_text("open a tab").unwrap();
    wait_for_posted(&mut harness);
    assert!(posted_text(&harness).contains("key_down t"));
    assert!(!*gate.0.lock().unwrap());
    release(&gate);
    wait_for_state(&mut harness, &["done"]);
    server.join().unwrap();
    harness.close();
}

#[test]
fn streamed_split_line_is_parsed_as_one_command() {
    let chunks = vec![
        sse_event("press ctrl+"),
        sse_event("t\n"),
        sse_event("done \"split\"\n"),
        "data: [DONE]\n\n".into(),
    ];
    let (url, _requests, server) = fake_sse_server(chunks, None);
    let planner = LlamaServerPlanner::new(&url, "test-model").unwrap();
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    run_task(&mut harness, "open a tab", &["done"]);
    assert!(posted_text(&harness).contains("key_down t"));
    server.join().unwrap();
    harness.close();
}

#[test]
fn streamed_deny_stops_later_lines() {
    let chunks = vec![
        sse_event("press ctrl+t\n"),
        sse_event("type \"format c:\"\n"),
        sse_event("press ctrl+l\n"),
        "data: [DONE]\n\n".into(),
    ];
    let (url, _requests, server) = fake_sse_server(chunks, None);
    let planner = LlamaServerPlanner::new(&url, "test-model").unwrap();
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    run_task(&mut harness, "do something", &["done"]);
    let posted = posted_text(&harness);
    assert!(posted.contains("key_down t"), "{posted}");
    assert!(!posted.contains("key_down l"), "{posted}");
    assert!(harness
        .client()
        .said
        .iter()
        .any(|text| text.contains("Blocked:")));
    server.join().unwrap();
    harness.close();
}

#[test]
fn streamed_confirm_waits_and_denial_drops_late_lines() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let chunks = vec![
        sse_event("press alt+f4\n"),
        format!(
            "{}{}data: [DONE]\n\n",
            sse_event("press ctrl+t\n"),
            sse_event("done \"late\"\n")
        ),
    ];
    let (url, _requests, server) = fake_sse_server(chunks, Some((1, gate.clone())));
    let planner = LlamaServerPlanner::new(&url, "test-model").unwrap();
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    harness
        .client()
        .set_confirmer(Box::new(FakeConfirmer::default()));
    harness.client().capture_once().unwrap();
    harness.client().send_text("close this").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while harness.client().pending_confirms().is_empty() && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    let pending = harness.client().pending_confirms();
    assert_eq!(pending.len(), 1);
    assert!(harness.handles.posted.borrow().is_empty());
    release(&gate);
    std::thread::sleep(Duration::from_millis(100));
    for _ in 0..4 {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    assert!(harness.handles.posted.borrow().is_empty());
    harness
        .client()
        .answer_confirm(&pending[0], false, "test")
        .unwrap();
    wait_for_state(&mut harness, &["done"]);
    assert!(harness.handles.posted.borrow().is_empty());
    server.join().unwrap();
    harness.close();
}

#[test]
fn stop_then_new_input_reclaims_the_streaming_planner() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let server_gate = gate.clone();
    let (send, _requests) = mpsc::channel();
    let server = std::thread::spawn(move || {
        for index in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_http_request(&stream);
            send.send(request).unwrap();
            let chunks = if index == 0 {
                vec![
                    sse_event("press ctrl+t\n"),
                    format!("{}data: [DONE]\n\n", sse_event("press ctrl+l\n")),
                ]
            } else {
                vec![sse_event("done \"new task\"\n"), "data: [DONE]\n\n".into()]
            };
            let body = chunks.concat();
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            if stream.write_all(headers.as_bytes()).is_err() {
                continue;
            }
            for (chunk_index, chunk) in chunks.iter().enumerate() {
                if index == 0 && chunk_index == 1 {
                    let (lock, changed) = &*server_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        let (next, timeout) = changed
                            .wait_timeout(released, Duration::from_secs(4))
                            .unwrap();
                        released = next;
                        if timeout.timed_out() {
                            break;
                        }
                    }
                }
                if stream.write_all(chunk.as_bytes()).is_err() {
                    break;
                }
                let _ = stream.flush();
            }
        }
    });
    let planner = LlamaServerPlanner::new(&format!("http://{address}"), "test-model").unwrap();
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    harness.client().capture_once().unwrap();
    harness.client().send_text("first task").unwrap();
    wait_for_posted(&mut harness);
    harness.client().dismiss_task(&json!(1)).unwrap();
    wait_for_state(&mut harness, &["stopped"]);
    harness.client().send_text("second task").unwrap();
    release(&gate);
    wait_for_state(&mut harness, &["done"]);
    let posted = posted_text(&harness);
    assert!(posted.contains("key_down t"), "{posted}");
    assert!(!posted.contains("key_down l"), "{posted}");
    assert!(!harness
        .client()
        .said
        .iter()
        .any(|text| text.contains("late")));
    server.join().unwrap();
    harness.close();
}

#[test]
fn guide_is_the_default_and_never_posts_acting_lines() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok("press ctrl+t\ndone \"guide\"".into())]);
    let mut harness =
        Harness::start(Mode::Guide, Box::new(planner), EchoSettings::default()).unwrap();
    run_task(&mut harness, "open a tab", &["done"]);
    assert!(harness.handles.posted.borrow().is_empty());
    assert!(harness
        .client()
        .said
        .iter()
        .any(|text| text.starts_with("Guide:")));
    harness.close();
}

#[test]
fn guide_point_draws_a_note_without_posting_input() {
    let (planner, _) =
        ScriptedPlanner::new(vec![Ok("point 600 320 \"Inbox\"\ndone \"pointed\"".into())]);
    let mut harness =
        Harness::start(Mode::Guide, Box::new(planner), EchoSettings::default()).unwrap();
    let overlay = RecordingOverlay::default();
    let drawn = overlay.drawn.clone();
    harness.client().set_overlay(Box::new(overlay));
    run_task(&mut harness, "show my inbox", &["done"]);
    assert!(drawn
        .borrow()
        .iter()
        .any(|entry| entry.contains("note") && entry.contains("Inbox")));
    assert!(harness.handles.posted.borrow().is_empty());
    harness.close();
}

#[test]
fn drive_is_refused_without_the_stored_settings_choice() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok("done \"no\"".into())]);
    let error = Harness::start(Mode::Drive, Box::new(planner), EchoSettings::default())
        .err()
        .unwrap_or_else(|| panic!("Drive unexpectedly started"));
    assert!(!error.is_empty());
}

#[test]
fn real_loopback_websocket_runs_the_same_fake_client() {
    let listener = desktop_agent::session::bind(0).unwrap();
    let address = listener.local_addr().unwrap();
    let (planner, _) = ScriptedPlanner::new(vec![Ok("press ctrl+t\ndone \"socket\"".into())]);
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        desktop_agent::session::serve_one(stream, Box::new(planner), EchoSettings::default(), None)
    });
    let url = format!("ws://{address}/v1/session");
    let transport = WsTransport::connect(&url, Duration::from_secs(2)).unwrap();
    let (backends, handles) = fakes::backends(Some(APP));
    let mut config = ClientConfig::new("freefall-windows/0.3");
    config.mode = Mode::Background;
    config.scope = CaptureScope::Private {
        display: 1,
        binding: APP,
        name: "FixtureApp".into(),
    };
    let mut client = Client::new(config, transport, backends);
    client.start(Duration::from_secs(2)).unwrap();
    client.capture_once().unwrap();
    client.send_text("open my inbox").unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut done = false;
    while Instant::now() < deadline && !done {
        if let Some(BrainEvent::TaskUpdated(update)) =
            client.pump(Duration::from_millis(40)).unwrap()
        {
            done = update.state == "done";
        }
        if !done {
            client.capture_once().unwrap();
        }
    }
    assert!(done, "results={:?} log={:?}", client.results, client.log);
    assert!(!handles.posted.borrow().is_empty());
    drop(client);
    server.join().unwrap().unwrap();
}

#[test]
fn workspaces_control_task_executes_and_reports_session_status() {
    let (client_transport, brain_transport) = mem_pair();
    let handle = SessionHandle::new();
    let brain_handle = handle.clone();
    let (planner, _) = ScriptedPlanner::new(vec![
        Ok("press ctrl+t\ndone \"control\"".into()),
        Ok("press alt+f4".into()),
    ]);
    let brain = std::thread::spawn(move || {
        Session::with_handle(
            brain_transport,
            Box::new(planner),
            EchoSettings::default(),
            None,
            brain_handle,
        )
        .run()
    });
    let (backends, handles) = fakes::backends(Some(APP));
    let mut config = ClientConfig::new("freefall-windows/0.3");
    config.mode = Mode::Background;
    config.scope = CaptureScope::Private {
        display: 1,
        binding: APP,
        name: "FixtureApp".into(),
    };
    let mut client = Client::new(config, client_transport, backends);
    client.start(Duration::from_secs(2)).unwrap();
    client.capture_once().unwrap();
    std::thread::sleep(Duration::from_millis(80));
    let mut control = Brain::with_session(Box::new(LinesPlanner), handle.clone());
    let response = control.handle(&json!({
        "op": "run_task",
        "text": "press ctrl+t",
        "mode": "background"
    }));
    let id = response["value"]["task_id"].as_u64().unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut done = false;
    while Instant::now() < deadline && !done {
        if let Some(BrainEvent::TaskUpdated(update)) =
            client.pump(Duration::from_millis(40)).unwrap()
        {
            done = update.state == "done";
        }
        if !done {
            client.capture_once().unwrap();
        }
    }
    assert!(
        done,
        "response={response} results={:?} log={:?}",
        client.results, client.log
    );
    assert!(!handles.posted.borrow().is_empty());
    let status = control.handle(&json!({"op": "task_status", "id": id}));
    assert_eq!(status["value"]["state"], "done", "{status}");
    assert_eq!(status["value"]["outcome"], "completed", "{status}");
    let posted_before = handles.posted.borrow().len();
    let risky = control.handle(&json!({
        "op": "run_task",
        "text": "press alt+f4",
        "mode": "background"
    }));
    let risky_id = risky["value"]["task_id"].as_u64().unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut done = false;
    while Instant::now() < deadline && !done {
        if let Some(BrainEvent::TaskUpdated(update)) =
            client.pump(Duration::from_millis(40)).unwrap()
        {
            done = update.state == "done";
        }
        if !done {
            client.capture_once().unwrap();
        }
    }
    assert!(done, "risky={risky} results={:?}", client.results);
    let status = control.handle(&json!({"op": "task_status", "id": risky_id}));
    assert_eq!(status["value"]["outcome"], "needs_input", "{status}");
    assert_eq!(handles.posted.borrow().len(), posted_before);
    drop(client);
    // The client may leave while the session sends its last label.
    let ended = brain.join().unwrap();
    assert!(
        ended.is_ok() || ended == Err("peer gone".into()),
        "{ended:?}"
    );
}

#[test]
fn instant_command_uses_fake_uia_without_a_model_and_guide_never_posts() {
    let (local, root) = local_state("instant");
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut harness, _handle) = Harness::start_local(
        Mode::Guide,
        Box::new(CountingPlanner(calls.clone())),
        EchoSettings::default(),
        local,
    )
    .unwrap();
    harness.handles.tree.borrow_mut().push(AxNode {
        role: "button".into(),
        title: Some("Inbox".into()),
        enabled: true,
        owner: Some(APP),
        rect: [600, 300, 100, 40],
        ..Default::default()
    });
    run_task(&mut harness, "open inbox", &["done"]);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(harness.handles.posted.borrow().is_empty());
    assert!(
        harness
            .client()
            .said
            .iter()
            .any(|text| text.contains("Guide: press #1")),
        "{:?}",
        harness.client().said
    );
    harness.close();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn finished_task_macro_replays_without_a_model_and_history_can_be_forgotten() {
    let (local, root) = local_state("macro");
    let (planner, contexts) = ScriptedPlanner::new(vec![
        Ok("press ctrl+t".into()),
        Ok("done \"finished\"".into()),
    ]);
    let (mut harness, handle) = Harness::start_local(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        local,
    )
    .unwrap();
    run_task(&mut harness, "open a tab", &["done"]);
    let mut control = Brain::with_session(Box::new(LinesPlanner), handle.clone());
    let saved = save_macro(&mut control, 1, "tab macro");
    assert_eq!(saved["value"]["steps"], 1, "{saved}");
    let model_calls = contexts.lock().unwrap().len();
    assert_eq!(model_calls, 2);

    let response = control.handle(&json!({
        "op": "run_task",
        "text": "macro:tab macro",
        "macro": "tab macro",
        "mode": "background"
    }));
    let id = response["value"]["task_id"].as_u64().unwrap();
    wait_task_id(&mut harness, id, "done");
    assert_eq!(contexts.lock().unwrap().len(), model_calls);
    let status = control.handle(&json!({"op": "task_status", "id": id}));
    assert_eq!(status["value"]["outcome"], "completed", "{status}");

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut history = control.handle(&json!({"op": "history"}));
    while history["value"].as_array().map_or(0, Vec::len) != 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        history = control.handle(&json!({"op": "history"}));
    }
    assert_eq!(history["value"].as_array().unwrap().len(), 2, "{history}");
    let forgotten = control.handle(&json!({"op": "forget_history"}));
    assert_eq!(forgotten["value"]["forgotten"], true);
    assert_eq!(
        control.handle(&json!({"op": "history"}))["value"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert!(root.join("macros.json").exists());
    assert!(
        control.handle(&json!({"op": "save_macro", "id": 1, "name": "forgotten"}))["error"]
            .as_str()
            .unwrap()
            .contains("unknown finished task")
    );
    harness.close();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn risky_macro_replay_asks_again_and_denial_posts_nothing() {
    let (local, root) = local_state("risky-macro");
    let (planner, contexts) = ScriptedPlanner::new(vec![
        Ok("press alt+f4".into()),
        Ok("done \"finished\"".into()),
    ]);
    let (mut harness, handle) = Harness::start_local(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        local,
    )
    .unwrap();
    let confirmer = FakeConfirmer::default();
    confirmer
        .script
        .borrow_mut()
        .push(Some(ConfirmAnswer::Approved));
    let asked = confirmer.asked.clone();
    harness.client().set_confirmer(Box::new(confirmer));
    run_task(&mut harness, "close this", &["done"]);
    assert_eq!(asked.borrow().len(), 1);
    let mut control = Brain::with_session(Box::new(LinesPlanner), handle.clone());
    save_macro(&mut control, 1, "risky macro");
    let model_calls = contexts.lock().unwrap().len();
    let posted_before = harness.handles.posted.borrow().len();
    assert!(std::fs::read_to_string(root.join("macros.json"))
        .unwrap()
        .contains("\"require_confirm\": true"));

    let response = control.handle(&json!({
        "op": "run_task",
        "text": "macro:risky macro",
        "macro": "risky macro",
        "mode": "background"
    }));
    let id = response["value"]["task_id"].as_u64().unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while asked.borrow().len() < 2 && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(40)).unwrap();
        harness.client().capture_once().unwrap();
    }
    assert_eq!(asked.borrow().len(), 2);
    assert_eq!(harness.handles.posted.borrow().len(), posted_before);
    let pending = harness.client().pending_confirms();
    assert_eq!(pending.len(), 1);
    harness
        .client()
        .answer_confirm(&pending[0], false, "fake-user")
        .unwrap();
    wait_task_id(&mut harness, id, "done");
    let status = control.handle(&json!({"op": "task_status", "id": id}));
    assert_eq!(status["value"]["outcome"], "needs_input", "{status}");
    assert_eq!(harness.handles.posted.borrow().len(), posted_before);
    assert_eq!(contexts.lock().unwrap().len(), model_calls);
    harness.close();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn streaming_still_starts_early_with_local_history_and_can_become_a_macro() {
    let (local, root) = local_state("stream");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let chunks = vec![
        sse_event("press ctrl+t\n"),
        format!("{}data: [DONE]\n\n", sse_event("done \"finished\"")),
    ];
    let (url, _requests, server) = fake_sse_server(chunks, Some((1, gate.clone())));
    let planner = LlamaServerPlanner::new(&url, "test-model").unwrap();
    let (mut harness, handle) = Harness::start_local(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        local,
    )
    .unwrap();
    harness.client().capture_once().unwrap();
    harness.client().send_text("open a tab").unwrap();
    wait_for_posted(&mut harness);
    assert!(!*gate.0.lock().unwrap());
    release(&gate);
    wait_for_state(&mut harness, &["done"]);
    server.join().unwrap();
    let mut control = Brain::with_session(Box::new(LinesPlanner), handle);
    let saved = save_macro(&mut control, 1, "streamed tab");
    assert_eq!(saved["value"]["steps"], 1, "{saved}");
    harness.close();
    std::fs::remove_dir_all(root).unwrap();
}

fn latest_task(handle: &SessionHandle) -> Value {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(task) = handle.tasks().into_iter().last() {
            if matches!(task["state"].as_str(), Some("done" | "stopped")) {
                return task;
            }
        }
        if Instant::now() >= deadline {
            panic!("no finished task in session handle: {:?}", handle.tasks());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_repeated_action_is_skipped_and_the_next_candidate_runs() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "type \"hello\"\ntype \"hello\"\ntype \"world!!\"\ndone \"finished\"".into(),
    )]);
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    run_task(&mut harness, "type both words", &["done"]);
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("unicode 5 chars").count(), 1, "{posted}");
    assert_eq!(posted.matches("unicode 7 chars").count(), 1, "{posted}");
    assert_eq!(harness.client().said.last().map(String::as_str), Some("finished"));
    harness.close();
}

#[test]
fn a_repeated_action_without_another_candidate_stops_plainly() {
    let handle = SessionHandle::new();
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "type \"hello\"\ntype \"hello\"".into(),
    )]);
    let mut harness = Harness::start_observed(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        handle.clone(),
    )
    .unwrap();
    run_task(&mut harness, "type hello", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "needs_input", "{task}");
    assert_eq!(task["end_reason"], "repeated_action", "{task}");
    let said = harness.client().said.join(" ");
    assert!(said.contains("I could not find a working way to do that"), "{said}");
    assert!(said.contains("type \"hello\" again"), "{said}");
    assert_eq!(posted_text(&harness).matches("unicode 5 chars").count(), 1);
    harness.close();
}

#[test]
fn a_slow_loop_is_stopped_before_it_repeats() {
    let handle = SessionHandle::new();
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "type \"aa\"\ntype \"bbb\"\ntype \"aa\"\ntype \"bbb\"".into(),
    )]);
    let mut harness = Harness::start_observed(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        handle.clone(),
    )
    .unwrap();
    run_task(&mut harness, "type a and b", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "needs_input", "{task}");
    assert_eq!(task["end_reason"], "slow_loop", "{task}");
    let said = harness.client().said.join(" ");
    assert!(said.contains("kept switching between"), "{said}");
    assert!(said.contains("I could not find a working way to do that"), "{said}");
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("unicode 2 chars").count(), 2, "{posted}");
    assert_eq!(posted.matches("unicode 3 chars").count(), 1, "{posted}");
    harness.close();
}

#[test]
fn three_plain_key_presses_in_a_row_are_allowed() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "press down\npress down\npress down\ndone \"moved\"".into(),
    )]);
    let mut harness =
        Harness::start(Mode::Background, Box::new(planner), EchoSettings::default()).unwrap();
    run_task(&mut harness, "move down the list", &["done"]);
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("key_down down").count(), 3, "{posted}");
    assert_eq!(harness.client().said.last().map(String::as_str), Some("moved"));
    harness.close();
}

#[test]
fn max_actions_setting_stops_a_task_with_its_reason() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "type \"a\"\ntype \"bb\"\ntype \"ccc\"".into(),
    )]);
    let (mut harness, handle) = Harness::start_with_max_actions(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        2,
    )
    .unwrap();
    run_task(&mut harness, "type three things", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "needs_input", "{task}");
    assert_eq!(task["end_reason"], "max_actions", "{task}");
    let said = harness.client().said.join(" ");
    assert!(said.contains("limit of 2 actions"), "{said}");
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("unicode 1 chars").count(), 1, "{posted}");
    assert_eq!(posted.matches("unicode 2 chars").count(), 1, "{posted}");
    assert!(!posted.contains("unicode 3 chars"), "{posted}");
    harness.close();
}

#[test]
fn no_progress_after_three_still_actions_says_what_it_tried() {
    let handle = SessionHandle::new();
    let (planner, contexts) = ScriptedPlanner::new(vec![
        Ok("type \"a\"".into()),
        Ok("type \"b\"".into()),
        Ok("type \"c\"".into()),
        Ok("done \"should not run\"".into()),
    ]);
    let mut harness = Harness::start_observed(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        handle.clone(),
    )
    .unwrap();
    harness.handles.changes.borrow_mut().extend(std::iter::repeat_n(Vec::new(), 1000));
    run_task(&mut harness, "type something", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "needs_input", "{task}");
    assert_eq!(task["end_reason"], "no_progress", "{task}");
    assert_eq!(contexts.lock().unwrap().len(), 3);
    let said = harness.client().said.join(" ");
    assert!(said.contains("nothing changed on the screen"), "{said}");
    assert!(said.contains("type \"a\"") && said.contains("type \"c\""), "{said}");
    assert!(said.contains("I could not find a working way to do that"), "{said}");
    harness.close();
}

#[test]
fn a_task_with_no_elements_stops_cleanly() {
    let handle = SessionHandle::new();
    let (planner, contexts) = ScriptedPlanner::new(vec![Ok(
        "type \"hello\"\ntype \"hello\"".into(),
    )]);
    let mut harness = Harness::start_observed(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        handle.clone(),
    )
    .unwrap();
    run_task(&mut harness, "type hello", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["end_reason"], "repeated_action", "{task}");
    let contexts = contexts.lock().unwrap();
    assert_eq!(
        contexts[0].elements.as_ref().map_or(0, |table| table.elements.len()),
        0
    );
    drop(contexts);
    assert!(harness
        .client()
        .said
        .iter()
        .any(|text| text.contains("I could not find a working way to do that")));
    harness.close();
}

#[test]
fn a_client_disconnect_mid_task_stops_the_task() {
    let handle = SessionHandle::new();
    let (planner, started, gate) = BlockingPlanner::new();
    let mut harness = Harness::start_observed(
        Mode::Drive,
        Box::new(planner),
        EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        },
        handle.clone(),
    )
    .unwrap();
    harness.client().capture_once().unwrap();
    harness.client().send_text("open my inbox").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !started.load(Ordering::SeqCst) && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    }
    assert!(started.load(Ordering::SeqCst));
    harness.client.take();
    release(&gate);
    let ended = harness.brain.take().unwrap().join().unwrap();
    assert!(ended.is_ok() || ended == Err("peer gone".into()), "{ended:?}");
    let task = latest_task(&handle);
    assert_eq!(task["state"], "stopped", "{task}");
    assert!(task["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|note| note == "session closed"), "{task}");
    assert!(harness.handles.posted.borrow().is_empty());
}

#[test]
fn freeze_during_action_guard_pauses_then_resumes() {
    let handle = SessionHandle::new();
    let (planner, started, gate) = GatedPlanner::new();
    let mut harness = Harness::start_observed(
        Mode::Drive,
        Box::new(planner),
        EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        },
        handle.clone(),
    )
    .unwrap();
    harness.client().capture_once().unwrap();
    harness.client().send_text("type one").unwrap();
    wait_for_posted(&mut harness);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !started.load(Ordering::SeqCst) && Instant::now() < deadline {
        let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
        harness.client().capture_once().unwrap();
    }
    assert!(started.load(Ordering::SeqCst));
    handle.freeze().unwrap();
    wait_for_state(&mut harness, &["paused"]);
    let _ = harness.client().pump(Duration::from_millis(20)).unwrap();
    let posted = harness.handles.posted.borrow().len();
    release(&gate);
    std::thread::sleep(Duration::from_millis(120));
    let _ = harness.client().pump(Duration::from_millis(40)).unwrap();
    assert_eq!(harness.handles.posted.borrow().len(), posted);
    handle.resume().unwrap();
    wait_for_state(&mut harness, &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "needs_input", "{task}");
    assert_eq!(task["end_reason"], "repeated_action", "{task}");
    assert_eq!(harness.handles.posted.borrow().len(), posted);
    assert!(harness
        .client()
        .said
        .iter()
        .any(|text| text.contains("I could not find a working way to do that")));
    harness.close();
}

#[test]
fn max_actions_one_runs_one_action_and_stops_the_rest_of_the_plan() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "type \"a\"\ntype \"bb\"\ndone \"should not run\"".into(),
    )]);
    let (mut harness, handle) = Harness::start_with_max_actions(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        1,
    )
    .unwrap();
    run_task(&mut harness, "type two things", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "needs_input", "{task}");
    assert_eq!(task["end_reason"], "max_actions", "{task}");
    let said = harness.client().said.join(" ");
    assert!(said.contains("limit of 1 action for one task"), "{said}");
    assert!(!said.contains("should not run"), "{said}");
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("unicode 1 chars").count(), 1, "{posted}");
    assert!(!posted.contains("unicode 2 chars"), "{posted}");
    harness.close();
}

#[test]
fn max_actions_one_still_completes_a_one_action_task() {
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "type \"a\"\ndone \"one action finished\"".into(),
    )]);
    let (mut harness, handle) = Harness::start_with_max_actions(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        1,
    )
    .unwrap();
    run_task(&mut harness, "type one thing", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "completed", "{task}");
    assert!(task["end_reason"].is_null(), "{task}");
    assert_eq!(
        harness.client().said.last().map(String::as_str),
        Some("one action finished")
    );
    assert_eq!(
        posted_text(&harness).matches("unicode 1 chars").count(),
        1
    );
    harness.close();
}

#[test]
fn a_task_that_needs_exactly_forty_actions_completes() {
    let mut lines: Vec<String> = (0..40).map(|index| format!("type \"word{index}\"")).collect();
    lines.push("done \"all forty done\"".into());
    let (planner, _) = ScriptedPlanner::new(vec![Ok(lines.join("\n"))]);
    let (mut harness, handle) = Harness::start_with_max_actions(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        40,
    )
    .unwrap();
    run_task(&mut harness, "type forty different words", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "completed", "{task}");
    assert!(task["end_reason"].is_null(), "{task}");
    assert_eq!(
        harness.client().said.last().map(String::as_str),
        Some("all forty done")
    );
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("unicode ").count(), 40, "{posted}");
    harness.close();
}

#[test]
fn a_forty_first_action_is_stopped_and_done_does_not_mask_the_limit() {
    let mut lines: Vec<String> = (0..41).map(|index| format!("type \"word{index}\"")).collect();
    lines.push("done \"should not run\"".into());
    let (planner, _) = ScriptedPlanner::new(vec![Ok(lines.join("\n"))]);
    let (mut harness, handle) = Harness::start_with_max_actions(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        40,
    )
    .unwrap();
    run_task(&mut harness, "type forty-one different words", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "needs_input", "{task}");
    assert_eq!(task["end_reason"], "max_actions", "{task}");
    let said = harness.client().said.join(" ");
    assert!(said.contains("limit of 40 actions for one task"), "{said}");
    assert!(!said.contains("should not run"), "{said}");
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("unicode ").count(), 40, "{posted}");
    harness.close();
}

#[test]
fn a_whole_plan_at_once_is_guarded_before_later_steps_run() {
    let handle = SessionHandle::new();
    let (planner, _) = ScriptedPlanner::new(vec![Ok(
        "type \"a\"\ntype \"bb\"\ntype \"a\"\ntype \"bb\"\ntype \"ccc\"\ndone \"should not run\""
            .into(),
    )]);
    let mut harness = Harness::start_observed(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        handle.clone(),
    )
    .unwrap();
    run_task(&mut harness, "type a and b", &["done"]);
    let task = latest_task(&handle);
    assert_eq!(task["outcome"], "needs_input", "{task}");
    assert_eq!(task["end_reason"], "slow_loop", "{task}");
    let said = harness.client().said.join(" ");
    assert!(said.contains("kept switching between"), "{said}");
    assert!(!said.contains("should not run"), "{said}");
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("unicode 1 chars").count(), 2, "{posted}");
    assert_eq!(posted.matches("unicode 2 chars").count(), 1, "{posted}");
    assert!(!posted.contains("unicode 3 chars"), "{posted}");
    harness.close();
}

#[test]
fn two_tasks_back_to_back_may_repeat_the_same_action() {
    let handle = SessionHandle::new();
    let (planner, _) = ScriptedPlanner::new(vec![
        Ok("type \"same\"\ndone \"first done\"".into()),
        Ok("type \"same\"\ndone \"second done\"".into()),
    ]);
    let mut harness = Harness::start_observed(
        Mode::Background,
        Box::new(planner),
        EchoSettings::default(),
        handle.clone(),
    )
    .unwrap();
    run_task(&mut harness, "type same once", &["done"]);
    run_task(&mut harness, "type same again", &["done"]);
    let tasks = handle.tasks();
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    for task in &tasks {
        assert_eq!(task["outcome"], "completed", "{task}");
        assert!(task["end_reason"].is_null(), "{task}");
    }
    assert_eq!(
        harness.client().said.last().map(String::as_str),
        Some("second done")
    );
    let posted = posted_text(&harness);
    assert_eq!(posted.matches("unicode 4 chars").count(), 2, "{posted}");
    harness.close();
}

#[test]
fn instant_command_on_a_risky_name_asks_first() {
    let (local, root) = local_state("instant-risky");
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut harness, _handle) = Harness::start_local(
        Mode::Background,
        Box::new(CountingPlanner(calls.clone())),
        EchoSettings::default(),
        local,
    )
    .unwrap();
    harness.handles.tree.borrow_mut().push(AxNode {
        role: "button".into(),
        title: Some("Delete account".into()),
        enabled: true,
        owner: Some(APP),
        rect: [600, 300, 100, 40],
        ..Default::default()
    });
    let confirmer = FakeConfirmer::default();
    confirmer
        .script
        .borrow_mut()
        .push(Some(ConfirmAnswer::Denied));
    let asked = confirmer.asked.clone();
    harness.client().set_confirmer(Box::new(confirmer));
    run_task(&mut harness, "switch to Delete account", &["done"]);
    assert_eq!(asked.borrow().len(), 1);
    assert!(harness.handles.posted.borrow().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    harness.close();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_pinned_client_is_told_that_a_local_planner_names_no_one() {
    let listener = session::bind(0).expect("a free port");
    let url = format!(
        "ws://127.0.0.1:{}/v1/session",
        listener.local_addr().expect("an address").port()
    );
    let config = PlannerConfig {
        planner: PlannerKind::Local,
        ..PlannerConfig::default()
    };
    let settings = std::env::temp_dir().join("desktop-agent-no-settings.json");
    std::thread::spawn(move || session::serve(listener, config, Some(settings)));
    let transport = WsTransport::connect(&url, Duration::from_secs(5)).expect("a connection");
    let (backends, _handles) = fakes::backends(Some(APP));
    let mut client = Client::new(
        ClientConfig::new("freefall-windows/0.3"),
        transport,
        backends,
    );
    let created = client.start(Duration::from_secs(5)).expect("a session");
    assert!(disclosure::recipients(&created, &|_| None).is_empty());
    assert!(disclosure::line(&created, &|_| None).starts_with("hosted services: none"));
}
