mod common;

use std::{
    fs,
    sync::{Arc, Mutex},
};

use common::TestDir;
use jarvis_core::{
    adapters::LaunchReceipt,
    setups::{LocalSetups, SetupPort},
    tools::ToolAdapters,
    ActionJournal, CancelToken, FullAccessSettings, JarvisCore, TurnResult, TurnStatus,
};

/// The real folder, but nothing is started.
struct Recorder {
    saved: LocalSetups,
    opened: Arc<Mutex<Vec<String>>>,
}

impl SetupPort for Recorder {
    fn find(&self, name: &str) -> jarvis_core::Result<String> {
        self.saved.find(name)
    }

    fn open(&self, name: &str, cancel: &CancelToken) -> jarvis_core::Result<LaunchReceipt> {
        cancel.check()?;
        let name = self.find(name)?;
        self.opened.lock().unwrap().push(name.clone());
        Ok(LaunchReceipt {
            detail: format!("Workspaces was asked to open {name}"),
            synthetic: false,
        })
    }
}

fn say(core: &mut JarvisCore, text: &str) -> TurnResult {
    core.handle_text(text, &CancelToken::new()).unwrap()
}

#[test]
fn a_setup_opens_by_name_after_a_yes_even_in_full_access() {
    let root = TestDir::new("setups");
    let folder = root.path().join("Workspaces");
    let opened = Arc::new(Mutex::new(Vec::new()));
    let setups = Recorder {
        saved: LocalSetups::new(folder.clone(), "never-started".into()),
        opened: Arc::clone(&opened),
    };
    let mut core = JarvisCore::builder()
        .with_adapters(ToolAdapters::default().with_setups(Arc::new(setups)))
        .with_full_access_settings(
            FullAccessSettings::open(root.path().join("settings.json")).unwrap(),
        )
        .with_action_journal(ActionJournal::open(root.path().join("actions.jsonl")).unwrap())
        .build()
        .unwrap();
    let refused = |core: &mut JarvisCore, text: &str| {
        let error = core.handle_text(text, &CancelToken::new()).unwrap_err();
        assert!(core.status().pending_confirmation.is_none());
        error.to_string()
    };
    assert!(refused(&mut core, "open setup coding").contains("no setups yet"));

    fs::create_dir_all(&folder).unwrap();
    let setup = r#"
        name = "Late work"
        monitors = [{ id = "m1", device_path = "x", layout = { kind = "grid", columns = 1, rows = 1, gap = 0 } }]
    "#;
    fs::write(folder.join("a.toml"), setup).unwrap();
    fs::write(folder.join("broken.toml"), "junk").unwrap();
    assert!(refused(&mut core, "open setup coding").contains("Late work"));
    assert!(say(&mut core, "open project")
        .response
        .contains("Which setup"));

    core.request_full_access(&CancelToken::new()).unwrap();
    say(&mut core, "I understand");
    for phrase in [
        "Open setup late work.",
        "open my Late Work setup",
        "start the late work project",
        "ouvre le projet late work",
    ] {
        let asked = say(&mut core, phrase);
        assert_eq!(asked.status, TurnStatus::ConfirmationRequired, "{phrase}");
        assert!(asked.response.contains("Late work"), "{phrase}");
        assert!(opened.lock().unwrap().is_empty());
        let id = asked.pending.as_ref().unwrap().id().to_string();
        let done = core.confirm(&id, &CancelToken::new()).unwrap();
        assert_eq!(done.status, TurnStatus::Completed);
        assert_eq!(opened.lock().unwrap().drain(..).as_slice(), ["Late work"]);
    }
    assert!(core.action_log().contains("[Workspaces]"));
}
