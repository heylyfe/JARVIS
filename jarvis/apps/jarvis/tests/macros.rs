mod common;

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use automation_macros::{save, Button, Event, Macro, Screen, Step};
use common::TestDir;
use jarvis_core::{
    adapters::LaunchReceipt,
    macros::{LocalMacros, MacroInfo, MacroPort},
    tools::ToolAdapters,
    ActionJournal, CancelToken, FullAccessSettings, JarvisCore, TurnResult, TurnStatus,
};

/// The real folder, but nothing is started.
struct Recorder {
    saved: LocalMacros,
    played: Arc<Mutex<Vec<String>>>,
}

impl MacroPort for Recorder {
    fn find(&self, name: &str) -> jarvis_core::Result<MacroInfo> {
        self.saved.find(name)
    }

    fn play(&self, name: &str, cancel: &CancelToken) -> jarvis_core::Result<LaunchReceipt> {
        cancel.check()?;
        let name = self.find(name)?.name;
        self.played.lock().unwrap().push(name.clone());
        Ok(LaunchReceipt {
            detail: format!("Automation was asked to play {name}"),
            synthetic: false,
        })
    }

    fn record(&self, name: &str, _cancel: &CancelToken) -> jarvis_core::Result<LaunchReceipt> {
        self.played.lock().unwrap().push(format!("record {name}"));
        Ok(LaunchReceipt {
            detail: "I'm watching".into(),
            synthetic: false,
        })
    }
}

fn save_macro(folder: &Path, name: &str) {
    let click = |at, down| Event {
        at,
        step: Step::Button {
            button: Button::Left,
            down,
            x: 5,
            y: 5,
        },
        on: None,
    };
    let screen = Screen {
        left: 0,
        top: 0,
        width: 100,
        height: 100,
    };
    let events = vec![click(0, true), click(40, false)];
    let mut new = Macro::from_recording(name.to_string(), screen, events).unwrap();
    new.repeat = 3;
    save(&folder.join(format!("{name}.json")), &new).unwrap();
}

fn setup(root: &TestDir) -> (JarvisCore, Arc<Mutex<Vec<String>>>) {
    let played = Arc::new(Mutex::new(Vec::new()));
    let macros = Recorder {
        saved: LocalMacros::new(root.path().join("macros"), "never-started".into()),
        played: Arc::clone(&played),
    };
    let core = JarvisCore::builder()
        .with_adapters(ToolAdapters::default().with_macros(Arc::new(macros)))
        .with_full_access_settings(
            FullAccessSettings::open(root.path().join("settings.json")).unwrap(),
        )
        .with_action_journal(ActionJournal::open(root.path().join("actions.jsonl")).unwrap())
        .build()
        .unwrap();
    (core, played)
}

fn say(core: &mut JarvisCore, text: &str) -> TurnResult {
    core.handle_text(text, &CancelToken::new()).unwrap()
}

#[test]
fn a_macro_plays_by_name_after_a_yes_even_in_full_access() {
    let root = TestDir::new("macros");
    save_macro(&root.path().join("macros"), "Morning setup");
    let (mut core, played) = setup(&root);
    core.request_full_access(&CancelToken::new()).unwrap();
    say(&mut core, "I understand");
    assert!(core.full_access_enabled());

    for phrase in [
        "Play macro morning setup.",
        "run my macro Morning Setup",
        "joue la macro morning setup",
        "do my morning setup macro",
    ] {
        let asked = say(&mut core, phrase);
        assert_eq!(asked.status, TurnStatus::ConfirmationRequired, "{phrase}");
        assert!(asked.response.contains("Morning setup"));
        assert!(asked.response.contains("1 click"));
        assert!(asked.response.contains("3 times"));
        assert!(played.lock().unwrap().is_empty());
        let id = asked.pending.as_ref().unwrap().id().to_string();
        let done = core.confirm(&id, &CancelToken::new()).unwrap();
        assert_eq!(done.status, TurnStatus::Completed);
        assert_eq!(
            played.lock().unwrap().drain(..).as_slice(),
            ["Morning setup"]
        );
    }
    let log = core.action_log();
    assert!(log.contains("[Automation]"), "{log}");
}

#[test]
fn unknown_or_missing_names_play_nothing_and_say_what_there_is() {
    let root = TestDir::new("macros-unknown");
    let (mut core, played) = setup(&root);
    let refused = |core: &mut JarvisCore| {
        let error = core
            .handle_text("play macro coffee", &CancelToken::new())
            .unwrap_err();
        assert!(core.status().pending_confirmation.is_none());
        error.to_string()
    };
    assert!(refused(&mut core).contains("no macros yet"));

    save_macro(&root.path().join("macros"), "Morning setup");
    assert!(refused(&mut core).contains("Morning setup"));

    assert!(say(&mut core, "play macro")
        .response
        .contains("Which macro"));
    let shell = say(&mut core, "run macros.exe");
    assert!(shell.pending.is_none());
    assert!(played.lock().unwrap().is_empty());
}

#[test]
fn watch_me_do_this_records_under_the_name_after_a_yes() {
    let root = TestDir::new("macros-record");
    let (mut core, started) = setup(&root);
    for (phrase, name) in [
        ("Watch me do this, call it morning setup.", "morning setup"),
        ("watch me do my invoices", "my invoices"),
        ("Regarde-moi faire les factures", "les factures"),
        ("learn this as coffee", "coffee"),
        ("Watch me do this", ""),
    ] {
        let asked = say(&mut core, phrase);
        assert_eq!(asked.status, TurnStatus::ConfirmationRequired, "{phrase}");
        assert!(asked.response.contains("mouse and keyboard"), "{phrase}");
        assert!(started.lock().unwrap().is_empty());
        let id = asked.pending.as_ref().unwrap().id().to_string();
        core.confirm(&id, &CancelToken::new()).unwrap();
        let begun: Vec<_> = started.lock().unwrap().drain(..).collect();
        assert_eq!(begun, [format!("record {name}")], "{phrase}");
    }
    let other = say(&mut core, "watch me doodle");
    assert!(other.pending.is_none());
}
