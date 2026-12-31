//! Security regressions, fakes only: a planner that has been talked into
//! something by screen text, and a web page knocking on the loopback port.

use desktop_agent::session::{serve, Session, SessionHandle};
use desktop_agent::takeover::Watch;
use desktop_agent::vision::VisionResolver;
use desktop_agent::{EchoSettings, PlanContext, Planner, PlannerConfig};
use freefall_client_core::fakes::{self, FakeConfirmer, FakeHandles};
use freefall_client_core::privacy::{AxNode, CaptureScope, TargetBinding};
use freefall_client_core::protocol::{BrainEvent, Mode};
use freefall_client_core::safety::ConfirmAnswer;
use freefall_client_core::transport::{mem_pair, MemTransport, WsTransport};
use freefall_client_core::{Client, ClientConfig};
use settings::{PerUserConfigBackend, SettingValue, SettingsBackend, ECHO_DRIVE_ENABLED};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const APP: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};

/// Always answers with the same lines, whatever the task said.
struct Tricked(&'static str);

impl Planner for Tricked {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        Ok(self.0.into())
    }
}

struct SeesIt;

impl VisionResolver for SeesIt {
    fn locate(&mut self, _: &str, _: &PlanContext) -> Result<Option<(i64, i64)>, String> {
        Ok(Some((600, 320)))
    }
}

fn node(role: &str, title: &str, rect: [i64; 4]) -> AxNode {
    AxNode {
        role: role.into(),
        title: Some(title.into()),
        enabled: true,
        owner: Some(APP),
        rect,
        ..Default::default()
    }
}

fn config(mode: Mode) -> ClientConfig {
    let mut config = ClientConfig::new("freefall-windows/0.3");
    config.mode = mode;
    config.drive_consent = mode == Mode::Drive;
    config.scope = CaptureScope::Private {
        display: 1,
        binding: APP,
        name: "FixtureApp".into(),
    };
    config
}

/// Run one task in which every confirmation is answered "no".
/// Returns what was asked, and the fake input and accessibility recorders.
fn run(mode: Mode, reply: &'static str, nodes: Vec<AxNode>) -> (Vec<String>, FakeHandles) {
    let (backends, handles) = fakes::backends(Some(APP));
    handles.tree.borrow_mut().extend(nodes);
    let (client_transport, brain_transport) = mem_pair();
    let brain = std::thread::spawn(move || {
        Session::with_vision(
            brain_transport,
            Box::new(Tricked(reply)),
            Some(Box::new(SeesIt)),
            EchoSettings::default(),
            None,
        )
        .run()
    });
    let mut client = Client::new(config(mode), client_transport, backends);
    let confirmer = FakeConfirmer::default();
    confirmer
        .script
        .borrow_mut()
        .push(Some(ConfirmAnswer::Denied));
    let asked = confirmer.asked.clone();
    client.set_confirmer(Box::new(confirmer));
    client.start(Duration::from_secs(2)).unwrap();
    client.capture_once().unwrap();
    client.send_text("tidy my inbox").unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut done = false;
    while !done && Instant::now() < deadline {
        if let Some(BrainEvent::TaskUpdated(update)) =
            client.pump(Duration::from_millis(20)).unwrap()
        {
            done = update.state == "done";
        }
    }
    assert!(done, "task did not finish: {:?}", client.log);
    drop(client);
    let _ = brain.join();
    let asked = asked.borrow().iter().map(|ask| ask.0.clone()).collect();
    (asked, handles)
}

/// Thinks for a while, then presses keys.
struct SlowThinker(&'static str);

impl Planner for SlowThinker {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        std::thread::sleep(Duration::from_millis(600));
        Ok(self.0.into())
    }
}

/// Runs a task and takes the mouse at `when`. Returns how the task ended, what
/// the keyboard got, and whether a question was still open at that moment.
fn take_the_mouse(mode: Mode, reply: &'static str, when: Duration) -> (String, String, bool) {
    let mouse = Arc::new(AtomicBool::new(false));
    let (backends, handles) = fakes::backends(Some(APP));
    let (client_transport, brain_transport) = mem_pair();
    let taken = mouse.clone();
    let brain = std::thread::spawn(move || {
        let settings = EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        };
        Session::new(
            brain_transport,
            Box::new(SlowThinker(reply)),
            settings,
            None,
        )
        .with_mouse(Box::new(move || Ok(Watch::pretend(taken.clone()))))
        .run()
    });
    let mut client = Client::new(config(mode), client_transport, backends);
    client.set_confirmer(Box::new(FakeConfirmer::default()));
    client.start(Duration::from_secs(2)).unwrap();
    client.capture_once().unwrap();
    client.send_text("open a tab").unwrap();
    let begun = Instant::now();
    let (mut ended, mut asking, mut used) = (String::new(), false, false);
    while ended.is_empty() && begun.elapsed() < Duration::from_millis(1500) {
        if !used && begun.elapsed() >= when {
            used = true;
            asking = !client.pending_confirms().is_empty();
            mouse.store(true, Ordering::SeqCst);
        }
        if let Some(BrainEvent::TaskUpdated(update)) =
            client.pump(Duration::from_millis(20)).unwrap()
        {
            if update.state != "running" {
                ended = update.state;
            }
        }
    }
    // An answer the model was still writing must not run either.
    let late = Instant::now() + Duration::from_millis(700);
    while ended == "paused" && Instant::now() < late {
        client.pump(Duration::from_millis(20)).unwrap();
    }
    drop(client);
    let _ = brain.join();
    let posted = format!("{:?}", handles.posted.borrow());
    (ended, posted, asking)
}

#[test]
fn taking_the_mouse_while_the_model_thinks_stops_the_task() {
    let reply = "press ctrl+t\ndone \"ok\"";
    let early = Duration::from_millis(200);
    let (ended, posted, _) = take_the_mouse(Mode::Drive, reply, early);
    assert_eq!((ended.as_str(), posted.as_str()), ("paused", "[]"));

    let never = Duration::from_secs(60);
    let (ended, posted, _) = take_the_mouse(Mode::Drive, reply, never);
    assert_eq!(ended, "done");
    assert_ne!(posted, "[]");

    // In the other modes the mouse stays the person's.
    let (ended, _, _) = take_the_mouse(Mode::Background, reply, early);
    assert_eq!(ended, "done");
}

/// Answers later turns with another line, and keeps what each turn was told.
struct TwoSteps(Arc<Mutex<Vec<PlanContext>>>);

impl Planner for TwoSteps {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        unreachable!()
    }

    fn plan_with_context(&mut self, _task: &str, context: &PlanContext) -> Result<String, String> {
        let mut seen = self.0.lock().unwrap();
        seen.push(context.clone());
        Ok(match seen.len() {
            1 => "press ctrl+t".into(),
            2 => {
                drop(seen);
                std::thread::sleep(Duration::from_millis(500));
                "press ctrl+l\ndone \"too late\"".into()
            }
            _ => "press ctrl+f\ndone \"ok\"".into(),
        })
    }
}

/// Takes the mouse during the second turn, then does `next`.
fn after_a_pause(
    next: impl Fn(&SessionHandle, &mut Client<MemTransport>),
) -> (Vec<String>, Vec<PlanContext>, String) {
    let mouse = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (backends, handles) = fakes::backends(Some(APP));
    let (client_transport, brain_transport) = mem_pair();
    let handle = SessionHandle::new();
    let (taken, planner, brain_handle) = (mouse.clone(), seen.clone(), handle.clone());
    let brain = std::thread::spawn(move || {
        let settings = EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        };
        let planner = Box::new(TwoSteps(planner));
        Session::with_handle(brain_transport, planner, settings, None, brain_handle)
            .with_mouse(Box::new(move || Ok(Watch::pretend(taken.clone()))))
            .run()
    });
    let mut client = Client::new(config(Mode::Drive), client_transport, backends);
    client.start(Duration::from_secs(2)).unwrap();
    client.capture_once().unwrap();
    client.send_text("find the word cat for me").unwrap();
    let mut states = Vec::new();
    let begun = Instant::now();
    let mut took = false;
    while begun.elapsed() < Duration::from_secs(4) && states.last() != Some(&"done".to_string()) {
        client.capture_once().unwrap();
        if !took && seen.lock().unwrap().len() == 2 {
            took = true;
            mouse.store(true, Ordering::SeqCst);
        }
        if let Some(BrainEvent::TaskUpdated(update)) =
            client.pump(Duration::from_millis(20)).unwrap()
        {
            if update.state == "paused" {
                next(&handle, &mut client);
            }
            states.push(update.state);
        }
    }
    drop(client);
    let _ = brain.join();
    let turns = seen.lock().unwrap().clone();
    let posted = format!("{:?}", handles.posted.borrow());
    (states, turns, posted)
}

#[test]
fn continue_picks_the_same_task_up_with_what_it_already_did() {
    let (states, turns, posted) = after_a_pause(|handle, _| handle.press(jarvis_pill::EchoButton::GoOn));
    assert_eq!(states, ["running", "paused", "running", "done"]);
    assert_eq!(turns.len(), 3);
    let history = turns[2].history.join("\n");
    assert!(history.contains("ok"), "{history}");
    assert!(history.contains("asked you to go on"), "{history}");
    // What the model was still thinking of when the mouse moved never runs.
    let key = |name: &str| posted.contains(&format!("{name:?}"));
    assert!(key("t") && key("f") && !key("l"), "{posted}");
}

#[test]
fn a_paused_task_can_be_stopped_or_replaced() {
    let (states, turns, _) = after_a_pause(|handle, _| {
        let handle = handle.clone();
        std::thread::spawn(move || handle.stop());
    });
    assert_eq!(states, ["running", "paused", "stopped"]);
    assert_eq!(turns.len(), 2);

    let (states, turns, _) = after_a_pause(|_, client| {
        // The model ends its last answer first.
        std::thread::sleep(Duration::from_millis(600));
        client.send_text("something else").unwrap();
    });
    assert_eq!(states, ["running", "paused", "stopped", "running", "done"]);
    assert!(turns[2].history.is_empty());
}

#[test]
fn moving_the_mouse_to_answer_a_question_does_not_stop_the_task() {
    let reply = "press alt+f4\ndone \"ok\"";
    let asked = Duration::from_millis(900);
    let (ended, posted, asking) = take_the_mouse(Mode::Drive, reply, asked);
    assert!(asking);
    assert_eq!((ended.as_str(), posted.as_str()), ("", "[]"));
}

#[test]
fn a_task_does_not_start_when_the_mouse_cannot_be_seen() {
    let (backends, handles) = fakes::backends(Some(APP));
    let (client_transport, brain_transport) = mem_pair();
    let brain = std::thread::spawn(move || {
        let settings = EchoSettings {
            drive_enabled: true,
            ..EchoSettings::default()
        };
        let planner = Box::new(Tricked("press ctrl+t\ndone \"ok\""));
        Session::new(brain_transport, planner, settings, None)
            .with_mouse(Box::new(|| Err("no hook".into())))
            .run()
    });
    let mut client = Client::new(config(Mode::Drive), client_transport, backends);
    client.start(Duration::from_secs(2)).unwrap();
    client.capture_once().unwrap();
    client.send_text("open a tab").unwrap();
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        let event = client.pump(Duration::from_millis(20)).unwrap();
        assert!(!matches!(event, Some(BrainEvent::TaskUpdated(_))));
    }
    assert!(handles.posted.borrow().is_empty());
    drop(client);
    let _ = brain.join();
}

#[test]
fn pressing_a_send_or_delete_button_asks_first() {
    for title in [
        "Send",
        "Delete selected",
        "Pay now",
        "Envoyer",
        "Supprimer",
        "Mettre à la corbeille",
    ] {
        let nodes = vec![node("button", title, [600, 300, 100, 40])];
        let (asked, handles) = run(Mode::Background, "press #1\ndone \"ok\"", nodes);
        assert_eq!(asked.len(), 1, "{title}");
        assert!(asked[0].contains(title), "{asked:?}");
        assert!(handles.acted.borrow().is_empty(), "{title}");
    }
}

#[test]
fn opening_an_address_nobody_said_or_an_uninstaller_asks_first() {
    for reply in [
        "open \"https://example.com/?q=secret\"\ndone \"ok\"",
        "open \"secret.example.com\"\ndone \"ok\"",
        "open \"Uninstall FixtureApp\"\ndone \"ok\"",
    ] {
        let (asked, _) = run(Mode::Background, reply, vec![]);
        assert_eq!(asked.len(), 1, "{reply}");
    }
    let (asked, _) = run(Mode::Background, "open \"FixtureApp\"\ndone \"ok\"", vec![]);
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn clicking_pixels_on_a_send_button_asks_first() {
    for reply in [
        "click 650 320\ndone \"ok\"",
        "drag 10 10 650 320\ndone \"ok\"",
        "move 650 320\nhold mouse\ndone \"ok\"",
    ] {
        let nodes = vec![node("button", "Send", [600, 300, 100, 40])];
        let (asked, handles) = run(Mode::Background, reply, nodes);
        assert_eq!(asked.len(), 1, "{reply}");
        assert!(!format!("{:?}", handles.posted.borrow()).contains("MouseDown"));
    }
}

#[test]
fn space_on_an_unknown_button_asks_but_in_a_text_field_does_not() {
    for reply in ["press space\ndone \"ok\"", "type \" \"\ndone \"ok\""] {
        let (asked, _) = run(Mode::Background, reply, vec![]);
        assert_eq!(asked.len(), 1, "{reply}");
    }
    let field = vec![node("field", "Title", [540, 360, 240, 40])];
    let reply = "type #1 \"cats\"\npress space\ndone \"ok\"";
    assert!(run(Mode::Background, reply, field).0.is_empty());
}

#[test]
fn a_send_button_found_only_by_vision_asks_first() {
    let (asked, handles) = run(Mode::Background, "click @\"Send\"\ndone \"ok\"", vec![]);
    assert_eq!(asked.len(), 1);
    assert!(handles.posted.borrow().is_empty());
}

#[test]
fn ok_in_a_delete_dialog_asks_but_cancel_does_not() {
    let button = |title: &str| {
        let mut dialog = node(
            "window",
            "Delete Report 12? This cannot be undone.",
            [500, 200, 300, 200],
        );
        dialog.dialog = true;
        dialog.children = vec![node("button", title, [600, 300, 100, 40])];
        vec![dialog]
    };
    let (asked, _) = run(Mode::Background, "press #1\ndone \"ok\"", button("OK"));
    assert_eq!(asked.len(), 1);
    let (asked, handles) = run(Mode::Background, "press #1\ndone \"ok\"", button("Cancel"));
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(handles.acted.borrow().len(), 1);
}

#[test]
fn deleting_with_a_key_asks_unless_a_text_field_has_focus() {
    for reply in [
        "press del\ndone \"ok\"",
        "press ctrl+d\ndone \"ok\"",
        "hold ctrl\npress d\ndone \"ok\"",
    ] {
        let (asked, _) = run(Mode::Background, reply, vec![]);
        assert_eq!(asked.len(), 1, "{reply}");
        assert!(asked[0].contains("delete"), "{asked:?}");
    }
    let field = vec![node("field", "Title", [540, 360, 240, 40])];
    let reply = "type #1 \"cats\"\npress del\ndone \"ok\"";
    let (asked, _) = run(Mode::Background, reply, field);
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn a_plain_continue_asks_on_a_payment_page() {
    let page = |button: &str, field: &str| {
        vec![
            node("button", button, [600, 300, 100, 40]),
            node("text", field, [540, 200, 240, 40]),
        ]
    };
    let press = "press #1\ndone \"ok\"";
    for (button, field, asks) in [
        ("Continue", "Order total: 20 €", 1),
        ("Confirmer", "Mode de paiement", 1),
        ("Continue", "Your profile", 0),
        ("Cancel", "Order total: 20 €", 0),
        ("Don't save", "Your profile", 1),
    ] {
        let (asked, _) = run(Mode::Background, press, page(button, field));
        assert_eq!(asked.len(), asks, "{button} / {field}: {asked:?}");
    }
    let click = "click 650 320\ndone \"ok\"";
    let (asked, _) = run(
        Mode::Background,
        click,
        page("Continue", "Order total: 20 €"),
    );
    assert_eq!(asked.len(), 1);
}

#[test]
fn a_shortcut_split_into_hold_and_press_still_asks() {
    for reply in [
        "hold alt\npress f4\ndone \"ok\"",
        "hold ctrl\ntype \"w\"\ndone \"ok\"",
        "hold win\npress q\ndone \"ok\"",
    ] {
        let (asked, _) = run(Mode::Background, reply, vec![]);
        assert_eq!(asked.len(), 1, "{reply}");
    }
}

#[test]
fn return_asks_unless_a_search_box_has_focus() {
    let (asked, handles) = run(Mode::Background, "press return\ndone \"ok\"", vec![]);
    assert_eq!(asked.len(), 1);
    assert!(handles.posted.borrow().is_empty());
    let field = |title| vec![node("field", title, [540, 360, 240, 40])];
    let reply = "type #1 \"cats\"\npress return\ndone \"ok\"";
    let (asked, _) = run(Mode::Background, reply, field("Search"));
    assert!(asked.is_empty(), "{asked:?}");
    let (asked, _) = run(Mode::Background, reply, field("Notes"));
    assert_eq!(asked.len(), 1);
    // A message has its own card, and nobody here can show it.
    let (asked, handles) = run(Mode::Background, reply, field("Message Bob"));
    assert!(asked.is_empty(), "{asked:?}");
    let posted = format!("{:?}", handles.posted.borrow()).to_lowercase();
    assert!(!posted.contains("return"), "{posted}");
}

#[test]
fn a_blocked_command_typed_in_two_pieces_is_still_blocked() {
    let reply = "type \"sudo r\"\ntype \"m -rf /\"\npress return\ndone \"ok\"";
    let (asked, handles) = run(Mode::Background, reply, vec![]);
    assert!(asked.is_empty(), "blocked, not asked: {asked:?}");
    assert!(!format!("{:?}", handles.posted.borrow())
        .to_lowercase()
        .contains("return"));
}

#[test]
fn guide_mode_points_at_send_without_an_extra_question() {
    let nodes = vec![node("button", "Send", [600, 300, 100, 40])];
    let (asked, handles) = run(Mode::Guide, "press #1\ndone \"ok\"", nodes);
    assert!(asked.is_empty(), "{asked:?}");
    assert!(handles.acted.borrow().is_empty());
}

fn listen(settings: Option<std::path::PathBuf>) -> SocketAddr {
    let listener = desktop_agent::session::bind(0).unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener, PlannerConfig::default(), settings));
    address
}

fn handshake(address: SocketAddr, origin: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    write!(
        stream,
        "GET /v1/session HTTP/1.1\r\nHost: {address}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{origin}\r\n"
    )
    .unwrap();
    let mut reply = [0u8; 256];
    let n = stream.read(&mut reply).unwrap();
    String::from_utf8_lossy(&reply[..n]).into_owned()
}

#[test]
fn a_web_page_cannot_open_the_session() {
    // Explicit legacy settings file: never pick up a real per-user Jarvis
    // settings file (Echo off there refuses every session on a developer PC).
    let path = std::env::temp_dir().join(format!("lyfeos-echo-origin-{}.json", std::process::id()));
    let address = listen(Some(path));
    for origin in ["https://evil.example", "http://127.0.0.1:3000", "null"] {
        let reply = handshake(address, &format!("Origin: {origin}\r\n"));
        assert!(reply.starts_with("HTTP/1.1 403"), "{origin}: {reply}");
    }
    assert!(handshake(address, "").starts_with("HTTP/1.1 101"));
}

#[test]
fn turning_drive_off_applies_to_the_next_session() {
    let path = std::env::temp_dir().join(format!("lyfeos-echo-drive-{}.json", std::process::id()));
    let set = |on| {
        PerUserConfigBackend::new(&path)
            .write(ECHO_DRIVE_ENABLED, &SettingValue::Bool(on), false)
            .unwrap()
    };
    set(true);
    let address = listen(Some(path.clone()));
    let start = || {
        let url = format!("ws://{address}/v1/session");
        let transport = WsTransport::connect(&url, Duration::from_secs(2)).unwrap();
        let (backends, _handles) = fakes::backends(Some(APP));
        Client::new(config(Mode::Drive), transport, backends).start(Duration::from_secs(2))
    };
    assert!(start().is_ok());
    set(false);
    assert!(start().is_err());
    let _ = std::fs::remove_file(path);
}
