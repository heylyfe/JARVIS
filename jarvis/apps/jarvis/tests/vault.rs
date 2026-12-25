mod common;

use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

use common::TestDir;
use jarvis_core::{
    adapters::VaultPort,
    tool::{ConfirmationRequirement, PermissionLevel},
    tools::ToolAdapters,
    ActionClass, ActionJournal, CancelToken, CoreError, FullAccessSettings, JarvisCore, LocalVault,
    RouteSource, TurnStatus, VerificationStatus,
};

fn core_with_vault(root: &Path) -> JarvisCore {
    let adapters = ToolAdapters::default().with_vault(Arc::new(LocalVault::new(root).unwrap()));
    JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap()
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, directory: &Path, entries: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if entry.file_type().unwrap().is_dir() {
                entries.insert(format!("{relative}/"), Vec::new());
                visit(root, &path, entries);
            } else {
                entries.insert(relative, fs::read(path).unwrap());
            }
        }
    }

    let mut entries = BTreeMap::new();
    visit(root, root, &mut entries);
    entries
}

#[test]
fn ask_my_vault_returns_note_sources_without_writing() {
    let root = TestDir::new("vault-read-only");
    root.write("alpha.md", "# Alpha Plan\nbody-marker lantern alpha\n");
    fs::create_dir(root.path().join("projects")).unwrap();
    root.write("projects/beta.markdown", "# Beta Notes\nlantern beta\n");
    root.write(".secret.md", "# Hidden Note\nlantern hidden\n");
    root.write("ignored.txt", "lantern text\n");
    let before = snapshot(root.path());
    let mut core = core_with_vault(root.path());

    let turn = core
        .handle_text("ask my vault lantern", &CancelToken::new())
        .unwrap();

    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.route, RouteSource::Deterministic);
    let execution = turn.execution.as_ref().unwrap();
    assert_eq!(execution.tool, "vault_search");
    assert_eq!(execution.verification.status, VerificationStatus::Verified);
    assert_eq!(
        execution.result.data["sources"].as_array().unwrap().len(),
        2
    );
    assert!(turn.response.contains("Sources:"));
    assert!(turn.response.contains("Alpha Plan (alpha.md)"));
    assert!(turn
        .response
        .contains("Beta Notes (projects/beta.markdown)"));
    assert!(!turn.response.contains("Hidden Note"));
    assert!(!turn.response.contains("body-marker"));
    assert_eq!(snapshot(root.path()), before);

    let log = core
        .handle_text("what did you just do", &CancelToken::new())
        .unwrap()
        .response;
    assert!(log.contains("[Notepad] vault search completed."), "{log}");
    assert_eq!(snapshot(root.path()), before);
}

#[test]
fn vault_is_unavailable_without_an_explicit_existing_root() {
    let mut core = JarvisCore::builder().build().unwrap();
    assert!(matches!(
        core.handle_text("ask my vault anything", &CancelToken::new()),
        Err(CoreError::ToolUnavailable(_))
    ));
    assert!(matches!(
        LocalVault::new("relative-vault"),
        Err(CoreError::InvalidInput(_))
    ));
    let root = TestDir::new("vault-missing");
    assert!(matches!(
        LocalVault::new(root.path().join("missing")),
        Err(CoreError::InvalidInput(_))
    ));
}

#[test]
fn scanner_skips_hidden_notes_and_non_markdown_files() {
    let root = TestDir::new("vault-hidden");
    root.write("visible.md", "# Visible\nsharedtoken\n");
    root.write(".hidden.md", "# Hidden\nsharedtoken\n");
    root.write("visible.txt", "sharedtoken\n");
    fs::create_dir(root.path().join(".private")).unwrap();
    root.write(".private/secret.md", "# Secret\nsharedtoken\n");
    let vault = LocalVault::new(root.path()).unwrap();

    let hits = vault
        .search("sharedtoken", 20, &CancelToken::new())
        .unwrap();

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Visible");
    assert_eq!(hits[0].rel_path, "visible.md");
}

#[cfg(unix)]
#[test]
fn scanner_skips_file_and_directory_symlinks() {
    use std::os::unix::fs::symlink;

    let root = TestDir::new("vault-symlinks");
    let outside = TestDir::new("vault-outside");
    root.write("visible.md", "# Visible\nsharedtoken\n");
    outside.write("outside.md", "# Outside\nsharedtoken\n");
    symlink(
        outside.path().join("outside.md"),
        root.path().join("linked.md"),
    )
    .unwrap();
    symlink(outside.path(), root.path().join("linked-directory")).unwrap();
    let vault = LocalVault::new(root.path()).unwrap();

    let hits = vault
        .search("sharedtoken", 20, &CancelToken::new())
        .unwrap();

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, "visible.md");
}

#[test]
fn scanner_validates_bounds_and_cancellation() {
    let root = TestDir::new("vault-bounds");
    root.write("note.md", "# Note\nsearchable\n");
    let vault = LocalVault::new(root.path()).unwrap();
    assert!(matches!(
        vault.search("!!!", 5, &CancelToken::new()),
        Err(CoreError::InvalidArguments(_))
    ));
    assert!(matches!(
        vault.search(&"a".repeat(513), 5, &CancelToken::new()),
        Err(CoreError::InvalidArguments(_))
    ));
    assert!(matches!(
        vault.search("searchable", 0, &CancelToken::new()),
        Err(CoreError::InvalidArguments(_))
    ));
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        vault.search("searchable", 5, &cancel),
        Err(CoreError::Cancelled)
    ));
}

#[test]
fn vault_tool_is_read_only_and_never_requires_confirmation() {
    let root = TestDir::new("vault-definition");
    let core = core_with_vault(root.path());
    let availability = core.tool_availability();
    let tool = availability
        .iter()
        .find(|tool| tool.definition.name == "vault_search")
        .unwrap();
    assert_eq!(tool.definition.action, ActionClass::ReadOnly);
    assert_eq!(tool.definition.permission, PermissionLevel::Read);
    assert_eq!(tool.definition.confirmation, ConfirmationRequirement::Never);
}

#[test]
fn full_access_journal_records_notepad_without_touching_the_vault() {
    let root = TestDir::new("vault-journal");
    let vault_root = root.path().join("notes");
    fs::create_dir(&vault_root).unwrap();
    fs::write(
        vault_root.join("note.md"),
        "# Journal Note\nuniquejournal\n",
    )
    .unwrap();
    let settings = root.path().join("settings.json");
    let log = root.path().join("actions.jsonl");
    let adapters =
        ToolAdapters::default().with_vault(Arc::new(LocalVault::new(&vault_root).unwrap()));
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .with_full_access_settings(FullAccessSettings::open(&settings).unwrap())
        .with_action_journal(ActionJournal::open(&log).unwrap())
        .build()
        .unwrap();
    core.request_full_access(&CancelToken::new()).unwrap();
    core.handle_text("I understand", &CancelToken::new())
        .unwrap();
    let before = snapshot(&vault_root);

    let turn = core
        .handle_text("ask my vault uniquejournal", &CancelToken::new())
        .unwrap();

    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(core.action_journal().recent()[0].app, "Notepad");
    assert!(core.action_log().contains("[Notepad]"));
    assert!(fs::read_to_string(&log)
        .unwrap()
        .contains("\"app\":\"Notepad\""));
    assert_eq!(snapshot(&vault_root), before);
    core.stop_full_access().unwrap();
    assert_eq!(core.action_journal().recent()[0].app, "JARVIS");
}
