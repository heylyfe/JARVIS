//! Voice control end to end, with fakes only at the edges: a transcript goes
//! in, and Echo's own client posts (or does not post) fake input. The control
//! port, session, safety gate and JARVIS Core in between are the real ones.

use desktop_agent::control::{self, ControlClient};
use desktop_agent::session::{Session, SessionHandle};
use desktop_agent::{Brain, EchoSettings, LinesPlanner, LocalState, Planner};
use freefall_client_core::fakes::{self, FakeConfirmer, FakeHandles};
use freefall_client_core::privacy::{AxNode, CaptureScope, TargetBinding};
use freefall_client_core::protocol::Mode;
use freefall_client_core::safety::ConfirmAnswer;
use freefall_client_core::transport::{mem_pair, MemTransport};
use freefall_client_core::{Client, ClientConfig};
use jarvis_host::{DesktopTask, HostCoreAdapter};
use lyfe_voice::contract::{Language, Transcription, VoiceInputEvent, VOICE_CONTRACT_VERSION};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::CancellationToken;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

const APP: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};
const ON: EchoSettings = EchoSettings {
    drive_enabled: true,
    voice_drive: true,
    agents: false,
};

struct Says(&'static str);

impl Planner for Says {
    fn may_start_early(&self, _task: &str) -> bool {
        true
    }

    fn plan(&mut self, _task: &str) -> Result<String, String> {
        Ok(self.0.into())
    }
}

struct Pc {
    client: Client<MemTransport>,
    handles: FakeHandles,
    adapter: HostCoreAdapter,
    agent: ControlClient,
    _endpoint: control::Endpoint,
    _dir: tempfile::TempDir,
    _history: tempfile::TempDir,
}

impl Pc {
    fn new(plan: &'static str, settings: EchoSettings) -> Self {
        let (client_transport, brain_transport) = mem_pair();
        let history = tempfile::tempdir().unwrap();
        let local = LocalState::with_root(history.path().to_path_buf())
            .with_apps(|| vec!["FixtureApp".into()]);
        let handle = SessionHandle::with_local_state(local);
        let session = handle.clone();
        std::thread::spawn(move || {
            Session::with_handle(
                brain_transport,
                Box::new(Says(plan)),
                settings,
                None,
                session,
            )
            .run()
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.json");
        let token = control::new_token();
        let (listener, endpoint) = control::bind(&path, &token).unwrap();
        let brain = Brain::with_session(Box::new(LinesPlanner), handle);
        std::thread::spawn(move || control::serve(listener, token, brain));

        let (backends, handles) = fakes::backends(Some(APP));
        handles.tree.borrow_mut().push(AxNode {
            role: "button".into(),
            title: Some("Send".into()),
            enabled: true,
            owner: Some(APP),
            rect: [600, 300, 100, 40],
            ..Default::default()
        });
        let mut config = ClientConfig::new("fake-echo-client");
        config.mode = Mode::Drive;
        config.drive_consent = true;
        config.scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
        let mut client = Client::new(config, client_transport, backends);
        let confirmer = FakeConfirmer::default();
        confirmer
            .script
            .borrow_mut()
            .push(Some(ConfirmAnswer::Denied));
        client.set_confirmer(Box::new(confirmer));
        client.start(Duration::from_secs(2)).unwrap();
        client.capture_once().unwrap();
        std::thread::sleep(Duration::from_millis(80));

        let agent = ControlClient::new(path);
        let mut adapter = HostCoreAdapter::new().unwrap();
        adapter
            .attach_hands_on_agent(Arc::new(agent.clone().with_voice_drive()))
            .unwrap();
        adapter.set_screen_free(true).unwrap();
        Self {
            client,
            handles,
            adapter,
            agent,
            _endpoint: endpoint,
            _dir: dir,
            _history: history,
        }
    }

    fn say(&self, text: &str) -> String {
        let mut transcription =
            Transcription::new(1, text.into(), Language::English, "fake-voice".into());
        transcription.is_final = true;
        transcription.detected_language = Some(Language::English);
        let event = VoiceInputEvent::TranscriptionFinal {
            contract_version: VOICE_CONTRACT_VERSION.into(),
            transcription,
        };
        match self
            .adapter
            .handle_event(&event, &CancellationToken::new())
            .unwrap()
        {
            CoreDirective::Speak(request) => request.text,
            other => panic!("expected speech, got {other:?}"),
        }
    }

    fn finish(&mut self) -> DesktopTask {
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            self.client.capture_once().unwrap();
            let _ = self.client.pump(Duration::from_millis(20)).unwrap();
            let task = self.adapter.poll_desktop_task().unwrap();
            if let Some(task) = task.filter(|task| !task.is_running()) {
                return task;
            }
        }
        panic!("task did not finish: {:?}", self.client.log);
    }

    fn posted(&self) -> usize {
        self.handles.posted.borrow().len()
    }
}

#[test]
fn a_spoken_task_acts_at_once_without_a_second_yes() {
    let mut pc = Pc::new("press ctrl+t\ndone \"ok\"", ON);
    assert_eq!(pc.say("Echo, open a new tab"), "On it: open a new tab");
    let task = pc.finish();
    assert_eq!(task.outcome.as_deref(), Some("completed"), "{task:?}");
    assert!(pc.posted() > 0);
    assert!(pc.client.confirms.is_empty());
    assert!(pc.adapter.pending_confirmation_id().unwrap().is_none());
}

#[test]
fn a_risky_step_still_asks_and_no_means_no() {
    for plan in ["press #1", "press alt+f4", "click 650 320"] {
        let mut pc = Pc::new(plan, ON);
        pc.say("Echo, send it");
        let task = pc.finish();
        assert_eq!(task.outcome.as_deref(), Some("needs_input"), "{plan}");
        assert_eq!(pc.client.confirms.len(), 1, "{plan}");
        assert_eq!(pc.posted(), 0, "{plan}");
    }
}

#[test]
fn saying_stop_in_english_or_french_stops_the_task() {
    for word in ["stop", "Arrête."] {
        // No client pump, so the first step stays unanswered.
        let mut pc = Pc::new("press ctrl+t", ON);
        pc.say("Echo, open a new tab");
        assert!(pc.say(word).contains("stopped"));
        assert_eq!(pc.finish().state, "stopped");
    }
}

#[test]
fn a_game_or_full_screen_app_blocks_and_stops_it() {
    let mut pc = Pc::new("press ctrl+t", ON);
    pc.adapter.set_screen_free(false).unwrap();
    assert!(pc.say("Echo, open a new tab").starts_with("Not now"));
    assert!(pc.adapter.poll_desktop_task().unwrap().is_none());
    assert!(pc.adapter.pending_confirmation_id().unwrap().is_none());

    pc.adapter.set_screen_free(true).unwrap();
    pc.say("Echo, open a new tab");
    pc.adapter.set_screen_free(false).unwrap();
    assert_eq!(pc.finish().state, "stopped");
}

#[test]
fn it_stays_off_without_the_setting_and_for_anything_not_spoken() {
    let off = EchoSettings {
        voice_drive: false,
        ..ON
    };
    let pc = Pc::new("press ctrl+t", off);
    let answer = pc.say("Echo, open a new tab");
    assert!(answer.contains("off in Settings"), "{answer}");
    assert!(pc.adapter.poll_desktop_task().unwrap().is_none());

    // Workspaces, macros and MCP clients use the same port.
    let mut pc = Pc::new("press ctrl+t", ON);
    let drive = json!({"op": "run_task", "text": "open a new tab", "mode": "drive"});
    assert!(pc.agent.call(drive).unwrap_err().contains("consent"));
    assert!(pc.agent.run_task("open a new tab").is_err());
    let _ = pc.client.pump(Duration::from_millis(50)).unwrap();
    assert_eq!(pc.posted(), 0);
}

#[test]
fn a_misheard_name_and_app_still_open_the_app_without_the_model() {
    // The model would press a key; opening an app presses none.
    for said in [
        "Eko, open fixture up.",
        "open FixtureApp",
        "ouvre fixtureapp",
    ] {
        let mut pc = Pc::new("press ctrl+t", ON);
        assert!(pc.say(said).starts_with("On it: "), "{said}");
        // The fake client refuses to open apps, so the note shows what it was asked.
        let task = pc.finish();
        assert!(
            task.notes
                .iter()
                .any(|note| note.contains("open \"FixtureApp\"")),
            "{task:?}"
        );
        assert_eq!(pc.posted(), 0, "{said}");
    }
}

#[test]
fn a_known_command_works_without_saying_echo_but_only_hands_on() {
    let mut pc = Pc::new("press alt+f4", ON);
    assert_eq!(pc.say("Copy that."), "On it: Copy that.");
    assert_eq!(pc.finish().outcome.as_deref(), Some("completed"));
    assert!(pc.posted() > 0);

    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter
        .attach_desktop_agent(Arc::new(pc.agent.clone()))
        .unwrap();
    pc.adapter = adapter;
    assert!(!pc.say("Copy that.").starts_with("On it"));
}

#[test]
fn the_screen_watcher_warms_up_once_and_frees_memory_while_a_game_is_in_front() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&calls);
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter.on_screen_free(move |free| seen.lock().unwrap().push(free));
    for free in [true, true, false, false, true] {
        adapter.set_screen_free(free).unwrap();
    }
    assert_eq!(*calls.lock().unwrap(), [true, false, false, true]);
}

#[test]
fn talking_while_it_works_waits_and_what_you_say_decides() {
    // No client pump before the talk key, so the first step stays unanswered.
    let start = || {
        let pc = Pc::new("press ctrl+t", ON);
        pc.say("Echo, book a table for three");
        assert_eq!(
            pc.adapter.hold_desktop_task().unwrap().unwrap().state,
            "paused"
        );
        pc
    };
    let state = |pc: &Pc| pc.adapter.poll_desktop_task().unwrap().unwrap();

    let pc = start();
    let id = state(&pc).id;
    assert_eq!(pc.say("No wait, make that four."), "Got it.");
    assert_eq!(state(&pc).id, id);

    let pc = start();
    assert_eq!(pc.say("continue"), "Going on.");

    let mut pc = start();
    assert!(pc.say("No.").contains("stopped"));
    assert_eq!(pc.finish().state, "stopped");

    let pc = start();
    let id = state(&pc).id;
    assert_eq!(pc.say("open FixtureApp"), "On it: open FixtureApp");
    assert_ne!(state(&pc).id, id);
}

#[test]
fn a_pause_only_prepares_a_task_for_echo() {
    let mut pc = Pc::new("press ctrl+t\ndone \"ok\"", ON);
    assert!(pc.adapter.wants_drafts());
    let words = "Echo, find the blue one";
    let draft = Transcription::new(1, words.into(), Language::English, "test".into());
    pc.adapter.draft(&draft);
    for _ in 0..20 {
        pc.client.pump(Duration::from_millis(15)).unwrap();
    }
    assert_eq!(pc.posted(), 0);
    pc.say(words);
    pc.finish();
    assert!(pc.posted() > 0);
}

#[test]
fn what_a_request_begins_with_opens_while_the_person_talks() {
    let mut pc = Pc::new("done \"ok\"", ON);
    *pc.handles.open_works.borrow_mut() = true;
    let hears = |pc: &mut Pc, words: &str| {
        let draft = Transcription::new(1, words.into(), Language::English, "test".into());
        let more = pc.adapter.draft(&draft);
        for _ in 0..10 {
            pc.client.pump(Duration::from_millis(15)).unwrap();
        }
        (more, pc.handles.opened.borrow().len())
    };
    // Whether it wants to hear more at once, and what has opened.
    assert_eq!(hears(&mut pc, "what is the weather"), (false, 0));
    assert_eq!(hears(&mut pc, "Echo, new tab"), (false, 0));
    assert_eq!(hears(&mut pc, "Echo"), (true, 0));
    assert_eq!(hears(&mut pc, "Echo, open FixtureApp"), (true, 0));
    assert_eq!(hears(&mut pc, "Echo, open FixtureApp and ty"), (true, 0));
    assert_eq!(hears(&mut pc, "Echo, open FixtureApp and type"), (false, 1));
    assert_eq!(pc.posted(), 0);
    let words = "Echo, open FixtureApp and type hello";
    assert_eq!(pc.say(words), "On it: open FixtureApp and type hello");
    let ended = pc.finish();
    assert_eq!(ended.outcome.as_deref(), Some("completed"));
    assert_eq!(pc.handles.opened.borrow().len(), 1);
    assert!(pc.posted() > 0);
}
