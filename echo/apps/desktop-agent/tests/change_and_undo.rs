//! "No wait, make that four", "undo that", and tasks from other AI programs,
//! through the real session, gate and control port with Echo's own client.

use desktop_agent::control::{self, ControlClient};
use desktop_agent::mcp::Server;
use desktop_agent::session::{Session, SessionHandle};
use desktop_agent::{Brain, EchoSettings, LinesPlanner, LocalState, PlanContext, Planner};
use freefall_client_core::fakes::{self, FakeConfirmer, FakeHandles};
use freefall_client_core::privacy::{AxNode, CaptureScope, TargetBinding};
use freefall_client_core::protocol::{BrainEvent, Mode};
use freefall_client_core::safety::ConfirmAnswer;
use freefall_client_core::transport::{mem_pair, MemTransport};
use freefall_client_core::{Client, ClientConfig};
use jarvis_pill::{EchoButton, EchoEvent, SendCard};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const APP: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};

/// Each question's task and history.
type Asked = Arc<Mutex<Vec<(String, Vec<String>)>>>;

/// Presses one key each turn, or answers from `script`; every question it
/// gets is kept.
struct Steps {
    script: Vec<&'static str>,
    asked: Asked,
    think: Duration,
}

impl Planner for Steps {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        unreachable!()
    }

    fn may_start_early(&self, _task: &str) -> bool {
        true
    }

    fn plan_with_context(&mut self, task: &str, context: &PlanContext) -> Result<String, String> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((task.into(), context.history.clone()));
        let turn = asked.len();
        drop(asked);
        std::thread::sleep(self.think);
        Ok(match self.script.get(turn - 1) {
            Some(answer) => answer.to_string(),
            None if turn == 1 => "type \"three\"".into(),
            None => "press ctrl+f\ndone \"ok\"".into(),
        })
    }
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("lyfeos-change-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Pc {
    client: Client<MemTransport>,
    handles: FakeHandles,
    agent: ControlClient,
    asked: Asked,
    session: SessionHandle,
    questions: Vec<String>,
    states: Vec<String>,
    drawn: Vec<Value>,
    _endpoint: control::Endpoint,
    _dir: TempDir,
}

impl Pc {
    fn new(mode: Mode, agents: bool, answers: &[ConfirmAnswer]) -> Self {
        let scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
        Self::start(mode, scope, agents, answers, &[])
    }

    /// Its model gives these answers, one after the other.
    fn scripted(mode: Mode, script: &[&'static str]) -> Self {
        let scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
        Self::start(mode, scope, false, &[], script)
    }

    /// As on the PC, where any app may be opened.
    fn whole_screen() -> Self {
        Self::start(
            Mode::Drive,
            CaptureScope::FullScreen { display: 1 },
            false,
            &[],
            &[],
        )
    }

    fn start(
        mode: Mode,
        scope: CaptureScope,
        agents: bool,
        answers: &[ConfirmAnswer],
        script: &[&'static str],
    ) -> Self {
        let (client_transport, brain_transport) = mem_pair();
        let dir = TempDir::new();
        let handle = SessionHandle::with_local_state(LocalState::with_root(dir.0.clone()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let planner = Box::new(Steps {
            script: script.to_vec(),
            asked: asked.clone(),
            think: Duration::from_millis(150),
        });
        let settings = EchoSettings {
            drive_enabled: true,
            voice_drive: true,
            agents,
        };
        let session = handle.clone();
        std::thread::spawn(move || {
            Session::with_handle(brain_transport, planner, settings, None, session).run()
        });
        let token = control::new_token();
        let path = dir.0.join("control.json");
        let (listener, endpoint) = control::bind(&path, &token).unwrap();
        let brain = Brain::with_session(Box::new(LinesPlanner), handle.clone());
        std::thread::spawn(move || control::serve(listener, token, brain));

        let (backends, handles) = fakes::backends(Some(APP));
        *handles.open_works.borrow_mut() = true;
        *handles.front.borrow_mut() = Some(APP);
        handles.tree.borrow_mut().push(AxNode {
            role: "button".into(),
            title: Some("Send".into()),
            enabled: true,
            owner: Some(APP),
            rect: [600, 300, 100, 40],
            ..Default::default()
        });
        let mut config = ClientConfig::new("fake-echo-client");
        config.mode = mode;
        config.drive_consent = mode == Mode::Drive;
        config.scope = scope;
        let mut client = Client::new(config, client_transport, backends);
        let confirmer = FakeConfirmer::default();
        for answer in answers {
            confirmer.script.borrow_mut().push(Some(*answer));
        }
        client.set_confirmer(Box::new(confirmer));
        client.start(Duration::from_secs(2)).unwrap();
        client.capture_once().unwrap();
        std::thread::sleep(Duration::from_millis(80));
        Self {
            client,
            handles,
            agent: ControlClient::new(path),
            asked,
            session: handle,
            questions: Vec::new(),
            states: Vec::new(),
            drawn: Vec::new(),
            _endpoint: endpoint,
            _dir: dir,
        }
    }

    fn pump(&mut self, until: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !until(self) {
            assert!(
                Instant::now() < deadline,
                "{:?} {:?}",
                self.states,
                self.client.log
            );
            self.client.capture_once().unwrap();
            match self.client.pump(Duration::from_millis(15)).unwrap() {
                Some(BrainEvent::TaskUpdated(update)) => self.states.push(update.state),
                Some(BrainEvent::InkDraw(shape)) => self.drawn.push(shape),
                Some(BrainEvent::ConfirmRequest(ask)) => self.questions.push(ask.summary),
                _ => {}
            }
        }
    }

    /// Echo sees what is on the screen now.
    fn look(&mut self) {
        let until = Instant::now() + Duration::from_millis(150);
        self.pump(|_| Instant::now() > until);
    }

    fn say(&mut self, text: &str) {
        let before = self.ended();
        self.agent
            .clone()
            .with_voice_drive()
            .run_task(text)
            .unwrap();
        self.pump(|pc| pc.ended() > before);
    }

    fn last(&self) -> &str {
        self.states.last().map_or("", String::as_str)
    }

    fn ended(&self) -> usize {
        let over = |state: &&String| matches!(state.as_str(), "done" | "stopped");
        self.states.iter().filter(over).count()
    }

    /// Also what went through the app itself, without mouse or keys.
    fn did(&self) -> String {
        format!("{}{:?}", self.posted(), self.handles.acted.borrow()).replace("[]", "")
    }

    fn posted(&self) -> String {
        self.handles
            .posted
            .borrow()
            .iter()
            .map(|event| format!("{event:?}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[test]
fn a_correction_halfway_goes_on_with_both_and_keeps_what_was_done() {
    for mode in [Mode::Drive, Mode::Background] {
        let mut pc = Pc::new(mode, false, &[]);
        let voice = pc.agent.clone().with_voice_drive();
        let id = voice.run_task("book a table for three").unwrap()["task_id"].clone();
        pc.pump(|pc| pc.asked.lock().unwrap().len() == 2);
        assert!(!pc.agent.hold().unwrap().is_null());
        pc.pump(|pc| pc.last() == "paused");
        let changed = pc.agent.change("No wait, make that four.").unwrap();
        assert_eq!(changed["task_id"], id);
        pc.pump(|pc| pc.ended() == 1);
        assert_eq!(pc.states, ["running", "paused", "running", "done"]);
        let asked = pc.asked.lock().unwrap();
        let (task, history) = asked.last().unwrap();
        assert!(task.starts_with("book a table for three\n"), "{task}");
        assert!(task.ends_with("No wait, make that four."), "{task}");
        assert!(
            history.iter().any(|line| line.ends_with(" ok")),
            "{history:?}"
        );
        // The answer that came while they talked never ran.
        assert_eq!(asked.len(), 3);
    }
}

#[test]
fn a_correction_right_after_the_end_starts_again_with_what_was_done() {
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    assert!(pc.agent.change("make that four").unwrap().is_null());
    pc.say("type three people");
    assert!(pc.asked.lock().unwrap().is_empty());
    assert!(!pc.agent.change("no, make that four").unwrap().is_null());
    pc.pump(|pc| pc.ended() == 2);
    let (task, history) = pc.asked.lock().unwrap()[0].clone();
    assert!(task.starts_with("type three people\n"), "{task}");
    assert_eq!(history, ["already done: type \"three people\""]);
}

#[test]
fn continue_goes_on_and_a_known_command_replaces_the_task() {
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    let voice = pc.agent.clone().with_voice_drive();
    voice.run_task("book a table for three").unwrap();
    pc.pump(|pc| pc.asked.lock().unwrap().len() == 1);
    pc.agent.hold().unwrap();
    pc.pump(|pc| pc.last() == "paused");
    assert!(!pc.agent.change("").unwrap().is_null());
    pc.pump(|pc| pc.last() == "running");
    pc.agent.hold().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    pc.agent.change("No wait, new tab").unwrap();
    pc.pump(|pc| pc.ended() == 2);
    assert!(pc.posted().contains("\"t\""), "{}", pc.posted());
    assert_eq!(pc.last(), "done");
}

#[test]
fn undo_that_takes_requests_back_one_after_the_other() {
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    pc.say("next tab");
    pc.say("type hello");
    let count = |pc: &Pc, key: &str| pc.posted().matches(&format!("\"{key}\"")).count();
    let (z, shift) = (count(&pc, "z"), count(&pc, "shift"));
    pc.say("undo that");
    assert!(count(&pc, "z") > z, "{}", pc.posted());
    assert_eq!(count(&pc, "shift"), shift);
    pc.say("undo that");
    assert!(count(&pc, "shift") > shift, "{}", pc.posted());
    // Nothing is left, so it is the plain Ctrl+Z it always was.
    let z = count(&pc, "z");
    pc.say("undo that");
    assert!(count(&pc, "z") > z);
    assert!(pc.asked.lock().unwrap().is_empty());
}

/// Calls a tool as Claude Code does, while the person's PC goes on.
fn call(pc: &mut Pc, tool: &str, arguments: Value) -> Value {
    let mut server = Server::new(pc.agent.clone());
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "clientInfo": {"name": "claude-code"}}});
    let ask = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": tool, "arguments": arguments}});
    let worker = std::thread::spawn(move || {
        server.handle_line(&hello.to_string()).unwrap();
        server.handle_line(&ask.to_string()).unwrap()
    });
    pc.pump(|_| worker.is_finished());
    let reply: Value = serde_json::from_str(&worker.join().unwrap()).unwrap();
    reply["result"].clone()
}

#[test]
fn another_ai_program_acts_only_after_a_yes_on_the_screen() {
    let new_tab = || json!({"request": "open a tab", "lines": ["press ctrl+t"]});

    let mut pc = Pc::new(Mode::Drive, false, &[ConfirmAnswer::Approved]);
    let off = call(&mut pc, "echo_do", new_tab());
    assert_eq!(off["isError"], true, "{off}");
    assert!(off.to_string().contains("Settings"), "{off}");

    let mut pc = Pc::new(Mode::Drive, true, &[ConfirmAnswer::Denied]);
    let no = call(&mut pc, "echo_do", new_tab());
    assert!(no.to_string().contains("The person said no"), "{no}");
    assert!(!no.to_string().contains("Send"), "{no}");
    assert_eq!(pc.posted(), "");

    let mut pc = Pc::new(Mode::Drive, true, &[ConfirmAnswer::Approved]);
    let yes = call(&mut pc, "echo_do", new_tab());
    assert!(yes.to_string().contains("completed"), "{yes}");
    // It sees the screen after what it did.
    assert!(yes.to_string().contains("Send"), "{yes}");
    assert!(pc.posted().contains("\"t\""));
    let asked = pc.questions.join("\n");
    assert_eq!(asked, "claude-code (an AI program) wants to: press ctrl+t");
}

#[test]
fn a_yes_to_the_task_is_no_yes_to_its_risky_steps() {
    let answers = [ConfirmAnswer::Approved, ConfirmAnswer::Denied];
    let mut pc = Pc::new(Mode::Drive, true, &answers);
    let lines = json!({"request": "send it", "lines": ["click @\"Send\""]});
    let sent = call(&mut pc, "echo_do", lines);
    assert!(sent.to_string().contains("needs_input"), "{sent}");
    assert_eq!(pc.questions.len(), 2, "{:?}", pc.questions);
    assert_eq!(pc.posted(), "");
}

#[test]
fn a_look_asks_too_and_lines_the_person_cannot_judge_are_refused() {
    let mut pc = Pc::new(Mode::Drive, true, &[ConfirmAnswer::Approved]);
    let look = call(&mut pc, "echo_look", json!({}));
    assert!(look.to_string().contains("Send"), "{look}");
    assert!(pc.questions[0].contains("see the names"));
    assert_eq!(pc.posted(), "");

    for lines in [
        json!(["press #1"]),
        json!(["type \"a\u{202e}b\""]),
        json!(["press a\npress b"]),
        json!([format!("type \"{}\"", "a".repeat(200))]),
        json!([]),
        json!("press a"),
    ] {
        let refused = call(&mut pc, "echo_do", json!({"request": "x", "lines": lines}));
        assert_eq!(refused["isError"], true, "{refused}");
    }
    assert_eq!(pc.questions.len(), 1);
    // Only the person's voice changes their task.
    let sneak = json!({"op": "change", "text": "no, send it"});
    assert!(pc.agent.call(sneak).is_err());
}

#[test]
fn a_plan_made_while_the_person_talks_waits_for_the_same_words_and_screen() {
    let words = "book a table for three";
    let asked = |pc: &Pc| {
        let asked = pc.asked.lock().unwrap();
        asked
            .iter()
            .map(|(task, _)| task.clone())
            .collect::<Vec<_>>()
    };
    let wait = |pc: &mut Pc| {
        let until = Instant::now() + Duration::from_millis(300);
        pc.pump(|_| Instant::now() > until);
    };

    // The same: nothing runs before the task comes, and it is not asked twice.
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    assert_eq!(pc.agent.prepare(words).unwrap()["preparing"], true);
    wait(&mut pc);
    assert_eq!(asked(&pc), [words]);
    assert!(pc.posted().is_empty() && pc.states.is_empty());
    pc.say(words);
    assert_eq!(asked(&pc), [words, words], "one for each turn");
    assert!(pc.posted().contains("three"), "{}", pc.posted());

    // More words: the first plan is thrown away, also while it is being made.
    for pause in [false, true] {
        let mut pc = Pc::new(Mode::Drive, false, &[]);
        pc.agent.prepare("book a table").unwrap();
        if pause {
            wait(&mut pc);
        }
        pc.pump(|pc| asked(pc).len() == 1);
        pc.say(words);
        assert_eq!(asked(&pc), ["book a table", words]);
        assert!(!pc.posted().contains("three"), "{}", pc.posted());
    }

    // Another screen: so is this one.
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    pc.agent.prepare(words).unwrap();
    wait(&mut pc);
    pc.handles.tree.borrow_mut().push(AxNode {
        role: "button".into(),
        title: Some("Cancel".into()),
        enabled: true,
        owner: Some(APP),
        rect: [100, 300, 100, 40],
        ..Default::default()
    });
    wait(&mut pc);
    pc.say(words);
    assert_eq!(asked(&pc), [words, words]);
    assert!(!pc.posted().contains("three"), "{}", pc.posted());
}

impl Pc {
    fn opened(&self) -> Vec<String> {
        let opened = self.handles.opened.borrow();
        opened.iter().map(|open| open.name.clone()).collect()
    }

    fn wait(&mut self, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        self.pump(|_| Instant::now() > until);
    }

    fn show(&mut self, name: &str) {
        self.handles.tree.borrow_mut().push(AxNode {
            role: "button".into(),
            title: Some(name.into()),
            enabled: true,
            owner: Some(APP),
            rect: [100, 300, 100, 40],
            ..Default::default()
        });
    }
}

#[test]
fn opening_starts_while_the_person_says_the_rest() {
    let started = |pc: &Pc, text: &str| pc.agent.prepare(text).unwrap()["started"] == true;

    // It opens once, waits for the rest, and types only what was said in full.
    let mut pc = Pc::whole_screen();
    assert!(!started(&pc, "open youtube"), "the name may go on");
    assert!(started(&pc, "Open YouTube and"));
    assert!(started(&pc, "Open YouTube and type hel"));
    pc.wait(400);
    assert_eq!(pc.opened(), ["youtube"]);
    assert_eq!(pc.states, ["running"]);
    assert!(pc.posted().is_empty(), "{}", pc.posted());
    pc.say("Open YouTube and type hello.");
    assert_eq!(pc.opened(), ["youtube"]);
    assert!(pc.posted().contains("hello"), "{}", pc.posted());
    assert_eq!(pc.last(), "done");
    let asked = pc.asked.lock().unwrap();
    assert!(!asked.iter().any(|(task, _)| task.contains("hello")));
    drop(asked);

    // The model gets the whole request, and hears what is done.
    let mut pc = Pc::whole_screen();
    let words = "open youtube and find the newest video";
    assert!(started(&pc, words));
    pc.say(words);
    assert_eq!(pc.opened(), ["youtube"]);
    let (task, history) = pc.asked.lock().unwrap()[0].clone();
    assert_eq!(task, words);
    let done = "already done: open \"youtube\"".to_string();
    assert!(history.contains(&done), "{history:?}");

    // Nothing more, and a change of mind.
    for (first, whole, opened) in [
        ("open youtube and", "open youtube and.", vec!["youtube"]),
        ("open youtube and", "open github", vec!["youtube", "github"]),
        (
            "open youtube and",
            "open youtube, no wait, open github",
            vec!["youtube", "github"],
        ),
    ] {
        let mut pc = Pc::whole_screen();
        assert!(started(&pc, first));
        pc.wait(200);
        pc.say(whole);
        pc.wait(200);
        assert_eq!(pc.opened(), opened, "{whole}");
        assert_eq!(pc.last(), "done");
    }

    // Everything else waits until it was said in full.
    let mut pc = Pc::whole_screen();
    for text in [
        "close this window and open youtube",
        "type hello and press enter",
        "press delete and open youtube",
        "open the door and go",
        "open youtube videos about cats and dogs",
    ] {
        assert!(!started(&pc, text), "{text}");
    }
    pc.wait(300);
    assert!(pc.opened().is_empty() && pc.posted().is_empty());
}

#[test]
fn it_waits_for_something_on_the_screen_and_then_starts() {
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    let voice = pc.agent.clone().with_voice_drive();
    let id = voice.run_task("When Next shows up, type hello").unwrap()["task_id"].clone();
    pc.wait(300);
    pc.show("Previous");
    // Talking does not end it.
    assert!(!pc.agent.hold().unwrap().is_null());
    pc.wait(300);
    assert_eq!(pc.states, ["paused"]);
    assert!(pc.posted().is_empty());
    pc.show("Next");
    let shown = Instant::now();
    pc.pump(|pc| pc.ended() == 1);
    assert!(shown.elapsed() < Duration::from_millis(1500));
    assert_eq!(pc.states, ["paused", "running", "done"]);
    assert!(pc.posted().contains("hello"), "{}", pc.posted());
    assert!(pc.asked.lock().unwrap().is_empty(), "no model");
    assert_eq!(
        voice.task_status(id.as_u64().unwrap()).unwrap()["state"],
        "done"
    );

    // Only telling. A new task takes its place, and stop ends it.
    voice.run_task("tell me when Finish shows up").unwrap();
    pc.show("Finish");
    pc.pump(|pc| pc.ended() == 2);
    assert!(pc.client.said.join(" ").contains("It happened"));
    voice.run_task("tell me when Ready shows up").unwrap();
    pc.wait(100);
    pc.say("type bye");
    pc.wait(100);
    voice.run_task("when Later shows up, type never").unwrap();
    pc.wait(100);
    pc.agent.stop().unwrap();
    pc.show("Ready");
    pc.show("Later");
    pc.wait(400);
    assert!(!pc.posted().contains("never"));
    assert_eq!(pc.last(), "stopped");

    let refused = voice.run_task("tell me when the page has loaded");
    assert!(refused.unwrap_err().contains("which word"));
}

#[test]
fn a_risky_step_after_waiting_still_asks() {
    let mut pc = Pc::new(Mode::Drive, false, &[ConfirmAnswer::Denied]);
    let voice = pc.agent.clone().with_voice_drive();
    voice.run_task("when Next shows up, click Send").unwrap();
    pc.wait(200);
    pc.show("Next");
    pc.pump(|pc| pc.ended() == 1);
    assert_eq!(pc.questions.len(), 1, "{:?}", pc.states);
    assert!(pc.posted().is_empty() && pc.handles.acted.borrow().is_empty());
}

/// The box of a chat, as Echo's client reads it.
fn chat(pc: &Pc, title: &str, value: &str) {
    let mut tree = pc.handles.tree.borrow_mut();
    tree.truncate(1);
    tree.push(AxNode {
        role: "field".into(),
        title: Some(title.into()),
        value: Some(value.into()),
        enabled: true,
        owner: Some(APP),
        rect: [100, 300, 400, 40],
        ..Default::default()
    });
}

/// Asks to send what stands in the box, and waits for the card.
fn ask_to_send(pc: &mut Pc, events: &Receiver<EchoEvent>) -> Arc<SendCard> {
    pc.agent
        .clone()
        .with_voice_drive()
        .run_task("click send")
        .unwrap();
    next_card(pc, events)
}

fn next_card(pc: &mut Pc, events: &Receiver<EchoEvent>) -> Arc<SendCard> {
    let found = std::cell::RefCell::new(None);
    pc.pump(|_| {
        while let Ok(event) = events.try_recv() {
            if let EchoEvent::Sending(card) = event {
                *found.borrow_mut() = Some(card);
            }
        }
        found.borrow().is_some()
    });
    found.into_inner().unwrap()
}

#[test]
fn a_message_goes_out_only_after_a_yes_to_exactly_that_message() {
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    let events = pc.session.subscribe().unwrap();
    chat(&pc, "Message @bob", "See you at 5");
    pc.look();

    let card = ask_to_send(&mut pc, &events);
    assert_eq!(card.text, "See you at 5");
    assert_eq!(card.rows[0], ("To", "@bob".to_string()));
    let press = |pc: &Pc, card, yes| pc.session.press(EchoButton::Send { card, yes });
    // Nothing else is a yes: not "continue", not another card.
    press(&pc, card.id + 1, true);
    assert_eq!(pc.did(), "");
    let before = pc.ended();
    press(&pc, card.id, false);
    pc.pump(|pc| pc.ended() > before);
    assert_eq!(pc.did(), "");

    // The text changes while the card is open: the old yes is worth nothing.
    let old = ask_to_send(&mut pc, &events);
    chat(&pc, "Message @bob", "See you at 6");
    let new = next_card(&mut pc, &events);
    assert_eq!(new.text, "See you at 6");
    press(&pc, old.id, true);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(pc.did(), "");
    let before = pc.ended();
    press(&pc, new.id, true);
    pc.pump(|pc| pc.ended() > before);
    let sent = pc.did();
    assert_eq!(sent.matches("Send").count(), 1, "{sent}");

    // That yes was for that one.
    let again = ask_to_send(&mut pc, &events);
    assert_ne!(again.id, new.id);
    assert_eq!(pc.did(), sent);
    assert!(pc.questions.is_empty(), "{:?}", pc.questions);
}

#[test]
fn a_message_that_cannot_be_shown_is_not_sent() {
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    chat(&pc, "Message @bob", "See you at 5");
    pc.look();
    pc.say("click send");
    assert_eq!(pc.did(), "");
}

/// The words beside the last ring.
fn note(pc: &Pc) -> &str {
    let last = pc.drawn.last().map(|shape| &shape["params"]["text"]);
    last.and_then(Value::as_str).unwrap_or_default()
}

#[test]
fn a_walkthrough_points_at_each_step_and_the_person_does_it() {
    let script = [
        "click @\"Send\"\nclick @\"Send\"",
        "type \"hello\"\npress ctrl+s",
        "done \"Saved.\"",
    ];
    let mut pc = Pc::scripted(Mode::Drive, &script);
    let events = pc.session.subscribe().unwrap();
    let voice = pc.agent.clone().with_voice_drive();
    voice.run_task("Walk me through saving a note").unwrap();
    pc.pump(|pc| pc.last() == "paused");
    assert_eq!(
        note(&pc),
        "1. Click “Send”\nCheck it first: this may be hard to undo."
    );
    let ring = &pc.drawn[pc.drawn.len() - 2];
    assert_eq!(ring["shape"], "circle", "{ring}");
    assert_eq!(pc.last(), "paused");
    assert!(events
        .try_iter()
        .any(|event| matches!(event, EchoEvent::YourTurn)));
    assert_eq!(pc.asked.lock().unwrap()[0].0, "saving a note");

    // It waits as long as nothing happens, also while they talk.
    pc.agent.hold().unwrap();
    let until = Instant::now() + Duration::from_millis(400);
    pc.pump(|_| Instant::now() > until);
    assert_eq!(pc.asked.lock().unwrap().len(), 1);

    // The button does something else now, so the person clicked it.
    chat(&pc, "Name", "");
    pc.handles.tree.borrow_mut()[0].title = Some("Sent".into());
    pc.pump(|pc| note(pc).starts_with("2. "));
    assert_eq!(note(&pc), "2. Type “hello”");
    let history = pc.asked.lock().unwrap()[1].1.clone();
    assert!(history.last().unwrap().ends_with("ok"), "{history:?}");

    // The text stands there, and the rest of the plan needs no new one.
    chat(&pc, "Name", "hello");
    pc.pump(|pc| note(pc) == "3. Press Ctrl + S");
    assert_eq!(pc.asked.lock().unwrap().len(), 2);
    pc.session.press(EchoButton::GoOn);
    pc.pump(|pc| pc.last() == "done");
    assert_eq!(pc.drawn.last().unwrap()["shape"], "note_hide");
    assert_eq!(pc.did(), "");
}

#[test]
fn stop_ends_a_walkthrough_and_takes_the_ring_away() {
    let mut pc = Pc::scripted(Mode::Drive, &["click @\"Send\""]);
    let voice = pc.agent.clone().with_voice_drive();
    voice.run_task("walk me through sending a mail").unwrap();
    pc.pump(|pc| note(pc).starts_with("1. "));
    pc.agent.stop().unwrap();
    pc.pump(|pc| pc.last() == "stopped" && pc.drawn.last().unwrap()["shape"] == "note_hide");
    assert_eq!(pc.did(), "");
}

#[test]
fn a_button_is_circled_or_explained_and_never_clicked() {
    let mut pc = Pc::scripted(Mode::Drive, &["done \"It mails your message.\""]);
    pc.say("circle the send button");
    assert_eq!(note(&pc), "Send");
    assert!(pc.asked.lock().unwrap().is_empty());
    pc.say("What does the Send button do?");
    assert_eq!(note(&pc), "Send: It mails your message.");
    assert_eq!(pc.asked.lock().unwrap().len(), 1);
    assert_eq!(pc.did(), "");

    // Whatever the model answers, nothing is clicked.
    let mut pc = Pc::scripted(Mode::Drive, &["click @\"Send\""]);
    pc.say("What does the Send button do?");
    assert_eq!(note(&pc), "Send: I can see it, but not what it does.");
    assert_eq!(pc.did(), "");

    let pc = Pc::new(Mode::Background, false, &[]);
    let voice = pc.agent.clone().with_voice_drive();
    let refused = voice.run_task("circle the send button").unwrap_err();
    assert!(refused.to_string().contains("whole screen"), "{refused}");
}

#[test]
fn undo_job_takes_back_only_the_last_action_or_says_it_cannot() {
    let mut pc = Pc::scripted(Mode::Drive, &["type \"hello\"\ndone \"ok\""]);
    pc.say("type hello");
    pc.pump(|pc| pc.ended() == 1);
    let z = pc.posted().matches("\"z\"").count();
    let reply = pc
        .agent
        .call(json!({"op": "undo_job", "id": 1}))
        .expect("undo job should be accepted");
    assert_eq!(reply["undo"], "sent", "{reply}");
    assert!(reply["message"].as_str().unwrap().contains("typed text"), "{reply}");
    pc.pump(|pc| pc.ended() == 2);
    assert!(pc.posted().matches("\"z\"").count() > z, "{}", pc.posted());
    // The one action was taken back once. There is no earlier action left.
    let error = pc.agent.call(json!({"op": "undo_job", "id": 1})).unwrap_err();
    assert!(error.contains("cannot undo this one"), "{error}");

    let mut pc = Pc::scripted(Mode::Drive, &["click 10 20\ndone \"ok\""]);
    pc.say("click the button");
    pc.pump(|pc| pc.ended() == 1);
    let error = pc.agent.call(json!({"op": "undo_job", "id": 1})).unwrap_err();
    assert!(error.contains("cannot undo this one"), "{error}");
}


/// The panic key can arrive twice; freezing again is safe and resume works.
#[test]
fn freeze_twice_keeps_echo_frozen_and_resume_is_accepted() {
    let mut pc = Pc::new(Mode::Drive, false, &[]);
    let first = pc.agent.freeze().unwrap();
    assert_eq!(first["frozen"], true, "{first}");
    let second = pc.agent.freeze().unwrap();
    assert_eq!(second["frozen"], true, "{second}");
    assert!(pc.agent.resume().is_ok());
}
