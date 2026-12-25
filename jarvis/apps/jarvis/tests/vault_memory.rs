mod common;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use common::TestDir;
use daily_core::app::Config as DailyConfig;
use jarvis_core::{
    adapters::{
        DailyBrief, DailyEntry, DailyEntryKind, DailyPort, VaultNote, VaultNoteReceipt, VaultPort,
        VaultSearchHit,
    },
    tool::{ConfirmationRequirement, PermissionLevel},
    tools::ToolAdapters,
    ActionClass, ActionJournal, CancelToken, CoreError, FullAccessSettings, JarvisCore, LocalDaily,
    LocalVault, RouteSource, TurnStatus, VerificationStatus,
};

#[derive(Default)]
struct FakeVaultState {
    saves: Vec<String>,
    forgets: usize,
    topic_calls: Vec<String>,
    today_calls: usize,
    notes: Vec<VaultNote>,
    today_notes: Vec<VaultNote>,
    last_saved: Option<String>,
}

#[derive(Clone, Default)]
struct FakeVault {
    state: Arc<Mutex<FakeVaultState>>,
}

impl FakeVault {
    fn state(&self) -> std::sync::MutexGuard<'_, FakeVaultState> {
        self.state.lock().unwrap()
    }
}

impl VaultPort for FakeVault {
    fn search(
        &self,
        _query: &str,
        _limit: usize,
        _cancel: &CancelToken,
    ) -> jarvis_core::Result<Vec<VaultSearchHit>> {
        Ok(Vec::new())
    }

    fn remember(&self, fact: &str, cancel: &CancelToken) -> jarvis_core::Result<VaultNoteReceipt> {
        cancel.check()?;
        let mut state = self.state();
        state.saves.push(fact.to_string());
        let rel_path = format!("Inbox/2026-12-21-memory-{}.md", state.saves.len());
        state.last_saved = Some(rel_path.clone());
        Ok(VaultNoteReceipt {
            title: "Memory fixture".to_string(),
            rel_path,
            trash_path: None,
            content_bytes: fact.len().saturating_add(64),
            verified: true,
            synthetic: true,
        })
    }

    fn forget(&self, cancel: &CancelToken) -> jarvis_core::Result<VaultNoteReceipt> {
        cancel.check()?;
        let mut state = self.state();
        state.forgets += 1;
        let rel_path = state
            .last_saved
            .clone()
            .unwrap_or_else(|| "Inbox/2026-12-21-memory-1.md".to_string());
        let trash_path = rel_path.replacen("Inbox/", ".trash/", 1);
        state.last_saved = None;
        Ok(VaultNoteReceipt {
            title: "Memory fixture".to_string(),
            rel_path,
            trash_path: Some(trash_path),
            content_bytes: 128,
            verified: true,
            synthetic: true,
        })
    }

    fn topic(
        &self,
        topic: &str,
        limit: usize,
        cancel: &CancelToken,
    ) -> jarvis_core::Result<Vec<VaultNote>> {
        cancel.check()?;
        let mut state = self.state();
        state.topic_calls.push(topic.to_string());
        Ok(state.notes.iter().take(limit).cloned().collect())
    }

    fn today(&self, cancel: &CancelToken) -> jarvis_core::Result<Vec<VaultNote>> {
        cancel.check()?;
        let mut state = self.state();
        state.today_calls += 1;
        Ok(state.today_notes.clone())
    }

    fn is_synthetic(&self) -> bool {
        true
    }
}

#[derive(Clone, Default)]
struct FakeDaily {
    entries: Vec<DailyEntry>,
    calls: Arc<AtomicUsize>,
}

impl FakeDaily {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl DailyPort for FakeDaily {
    fn today(&self, cancel: &CancelToken) -> jarvis_core::Result<DailyBrief> {
        cancel.check()?;
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(DailyBrief {
            entries: self.entries.clone(),
            synthetic: true,
        })
    }

    fn is_synthetic(&self) -> bool {
        true
    }
}

fn core_with_fakes(vault: &FakeVault, daily: &FakeDaily) -> JarvisCore {
    let adapters = ToolAdapters::default()
        .with_vault(Arc::new(vault.clone()))
        .with_daily(Arc::new(daily.clone()));
    JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap()
}

fn note(title: &str, rel_path: &str, excerpt: &str) -> VaultNote {
    VaultNote {
        title: title.to_string(),
        rel_path: rel_path.to_string(),
        excerpt: excerpt.to_string(),
    }
}

fn write_note(root: &Path, rel_path: &str, content: &str) -> PathBuf {
    let path = root.join(rel_path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, content).unwrap();
    path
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
fn save_and_forget_require_confirmation_and_log_plain_language() {
    let vault = FakeVault::default();
    let daily = FakeDaily::default();
    let mut core = core_with_fakes(&vault, &daily);
    let fact = "raw-fact-marker";

    let pending = core
        .handle_text(&format!("remember this {fact}"), &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(!pending.response.contains(fact));
    assert!(vault.state().saves.is_empty());

    let saved = core.handle_text("yes", &CancelToken::new()).unwrap();
    assert_eq!(saved.status, TurnStatus::Completed);
    assert_eq!(saved.route, RouteSource::Confirmation);
    assert_eq!(saved.execution.as_ref().unwrap().tool, "vault_remember");
    assert_eq!(vault.state().saves, [fact]);
    assert!(!saved.response.contains(fact));
    assert!(core
        .action_log()
        .contains("[Notepad] remembered in vault Inbox without verification."));
    assert!(!core.action_log().contains(fact));

    let pending = core
        .handle_text("forget that?", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert_eq!(vault.state().forgets, 0);
    let forgotten = core.handle_text("yes", &CancelToken::new()).unwrap();
    assert_eq!(forgotten.status, TurnStatus::Completed);
    assert_eq!(forgotten.execution.as_ref().unwrap().tool, "vault_forget");
    assert_eq!(vault.state().forgets, 1);
    assert!(core
        .action_log()
        .contains("[Notepad] moved note to .trash without verification."));
    assert!(!core.action_log().contains(fact));
}

#[test]
fn full_access_still_confirms_memory_writes_and_journal_excludes_content() {
    let root = TestDir::new("vault-memory-full-access");
    let settings = root.path().join("full-access.json");
    let log = root.path().join("actions.jsonl");
    let vault = FakeVault::default();
    vault.state().notes.push(note(
        "Topic fixture",
        "Projects/topic.md",
        "raw-topic-excerpt-marker",
    ));
    vault.state().today_notes.push(note(
        "Today fixture",
        "Inbox/today.md",
        "raw-today-excerpt-marker",
    ));
    let daily = FakeDaily {
        entries: vec![DailyEntry {
            id: "event-1".to_string(),
            title: "raw-event-title-marker".to_string(),
            subtitle: "Event · raw-event-subtitle-marker".to_string(),
            kind: DailyEntryKind::Event,
            start_unix_ms: 1,
        }],
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let adapters = ToolAdapters::default()
        .with_vault(Arc::new(vault.clone()))
        .with_daily(Arc::new(daily.clone()));
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .with_full_access_settings(FullAccessSettings::open(&settings).unwrap())
        .with_action_journal(ActionJournal::open(&log).unwrap())
        .build()
        .unwrap();
    core.request_full_access(&CancelToken::new()).unwrap();
    core.handle_text("I understand", &CancelToken::new())
        .unwrap();
    assert!(core.full_access_enabled());

    let fact = "raw-full-access-fact-marker";
    let pending = core
        .handle_text(&format!("remember this {fact}"), &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(vault.state().saves.is_empty());
    let availability = core.tool_availability();
    let remember = availability
        .iter()
        .find(|tool| tool.definition.name == "vault_remember")
        .unwrap();
    assert_eq!(
        remember.definition.confirmation,
        ConfirmationRequirement::Always
    );
    core.handle_text("yes", &CancelToken::new()).unwrap();
    assert_eq!(vault.state().saves, [fact]);

    let topic = core
        .handle_text(
            "what do you know about raw-topic-marker",
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(topic.status, TurnStatus::Completed);
    assert!(topic.response.contains("raw-topic-excerpt-marker"));
    assert!(topic.response.contains("Topic fixture (Projects/topic.md)"));

    let brief = core
        .handle_text("morning brief?", &CancelToken::new())
        .unwrap();
    assert_eq!(brief.status, TurnStatus::Completed);
    assert!(brief.response.contains("raw-event-title-marker"));
    assert!(brief.response.contains("raw-today-excerpt-marker"));

    let pending = core
        .handle_text("forget that?", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert_eq!(vault.state().forgets, 0);
    let denied = core.handle_text("no", &CancelToken::new()).unwrap();
    assert_eq!(denied.status, TurnStatus::Refused);
    assert_eq!(vault.state().forgets, 0);

    let journal = fs::read_to_string(&log).unwrap();
    let visible_log = core.action_log();
    for marker in [
        fact,
        "raw-topic-marker",
        "raw-topic-excerpt-marker",
        "raw-event-title-marker",
        "raw-event-subtitle-marker",
        "raw-today-excerpt-marker",
    ] {
        assert!(!journal.contains(marker), "journal leaked {marker}");
        assert!(!visible_log.contains(marker), "visible log leaked {marker}");
        assert!(!format!("{:?}", core.audit()).contains(marker));
    }
    assert!(journal.contains("Remembered one note in the vault Inbox"));
    assert!(journal.contains("Answered from included vault notes"));
    assert!(journal.contains("Completed a read-only morning brief"));
    assert!(visible_log.contains(".trash"));
}

#[test]
fn topic_and_empty_brief_use_fake_backends_read_only() {
    let vault = FakeVault::default();
    vault.state().notes.push(note(
        "Lantern plan",
        "Projects/lantern.md",
        "lantern excerpt",
    ));
    let daily = FakeDaily::default();
    let mut core = core_with_fakes(&vault, &daily);

    let topic = core
        .handle_text("what do you know about lantern", &CancelToken::new())
        .unwrap();
    assert_eq!(topic.status, TurnStatus::Completed);
    assert_eq!(topic.route, RouteSource::Deterministic);
    assert_eq!(
        topic.execution.unwrap().verification.status,
        VerificationStatus::Unverified
    );
    assert!(topic.response.contains("lantern excerpt"));
    assert!(topic
        .response
        .contains("Sources: Lantern plan (Projects/lantern.md)"));
    assert_eq!(vault.state().topic_calls, ["lantern"]);
    assert!(core
        .action_log()
        .contains("[Notepad] answered from vault notes without verification."));

    let brief = core
        .handle_text("morning brief?", &CancelToken::new())
        .unwrap();
    assert_eq!(brief.status, TurnStatus::Completed);
    assert!(brief
        .response
        .contains("No Calendar events or Clock alarms are scheduled today."));
    assert!(brief
        .response
        .contains("No included vault notes are tagged #today."));
    assert_eq!(daily.calls(), 1);
    assert_eq!(vault.state().today_calls, 1);
    assert!(vault.state().saves.is_empty());
    assert_eq!(vault.state().forgets, 0);
    assert!(core
        .action_log()
        .contains("[Daily] morning brief completed without verification."));

    let availability = core.tool_availability();
    for name in ["vault_topic", "morning_brief"] {
        let tool = availability
            .iter()
            .find(|tool| tool.definition.name == name)
            .unwrap();
        assert_eq!(tool.definition.action, ActionClass::ReadOnly);
        assert_eq!(tool.definition.permission, PermissionLevel::Read);
        assert_eq!(tool.definition.confirmation, ConfirmationRequirement::Never);
    }
}

#[test]
fn local_vault_applies_owner_excludes_without_modifying_settings() {
    let root = TestDir::new("vault-memory-excludes");
    write_note(
        root.path(),
        "visible.md",
        "# Visible\nsharedtoken public-excerpt\n",
    );
    write_note(
        root.path(),
        "Private/diary.md",
        "# Diary\nsharedtoken private\n",
    );
    write_note(
        root.path(),
        "Secrets/diary.md",
        "# Secrets\nsharedtoken secret\n",
    );
    write_note(
        root.path(),
        "Custom/note.md",
        "# Custom\nsharedtoken custom\n",
    );
    write_note(
        root.path(),
        "Opted.md",
        "---\nai: false\n---\n# Opted\nsharedtoken opted\n",
    );
    write_note(
        root.path(),
        "PrivateTrue.md",
        "---\nprivate: true\n---\n# Private\nsharedtoken private\n",
    );
    write_note(
        root.path(),
        "keys-note.md",
        "# Keys\ntoken: abcdefgh\nsharedtoken credential\n",
    );
    write_note(
        root.path(),
        "passwords.md",
        "# Passwords\nsharedtoken password\n",
    );
    let settings = root.path().join("settings.json");
    fs::write(
        &settings,
        r#"{
  "version": 2,
  "values": {
    "vault_mcp.exclude": {
      "type": "string_list",
      "value": ["Custom/"]
    }
  }
}"#,
    )
    .unwrap();
    let before = fs::read(&settings).unwrap();
    let vault = LocalVault::from_settings(root.path(), Some(&settings)).unwrap();

    let notes = vault.topic("sharedtoken", 3, &CancelToken::new()).unwrap();

    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].rel_path, "visible.md");
    assert_eq!(notes[0].excerpt, "sharedtoken public-excerpt");
    assert_eq!(fs::read(&settings).unwrap(), before);

    fs::write(&settings, r#"{"version":1,"theme":"default"}"#).unwrap();
    let version_one = fs::read(&settings).unwrap();
    assert!(matches!(
        LocalVault::from_settings(root.path(), Some(&settings)),
        Err(CoreError::InvalidInput(_))
    ));
    assert_eq!(fs::read(&settings).unwrap(), version_one);

    fs::write(
        &settings,
        r#"{"version":2,"values":{"vault_mcp.exclude":{"type":"string","value":"Custom/"}}}"#,
    )
    .unwrap();
    assert!(matches!(
        LocalVault::from_settings(root.path(), Some(&settings)),
        Err(CoreError::InvalidInput(_))
    ));
}

#[test]
fn local_vault_hides_private_notes_however_they_are_written() {
    let root = TestDir::new("vault-memory-spellings");
    for (name, text) in [
        ("visible.md", "# Visible\nsharedtoken\n"),
        ("a.md", "---\nPrivate: yes\n---\nsharedtoken\n"),
        ("b.md", "---\nai: false # mine\n---\nsharedtoken\n"),
        ("c.md", "\u{feff}---\nprivate: true\n---\nsharedtoken\n"),
        ("d.md", "MISTRAL_API_KEY=abcdefgh12345678\nsharedtoken\n"),
        ("Journal/day.md", "sharedtoken\n"),
        ("Plan.md", "sharedtoken\n"),
    ] {
        write_note(root.path(), name, text);
    }
    let exclude = ["Journal/*".to_string(), "./Plan".to_string()];
    let vault = LocalVault::with_excludes(root.path(), &exclude).unwrap();
    let notes = vault.search("sharedtoken", 20, &CancelToken::new()).unwrap();
    let seen: Vec<_> = notes.iter().map(|note| note.rel_path.as_str()).collect();
    assert_eq!(seen, ["visible.md"]);

    let settings = root.path().join("settings.json");
    fs::write(
        &settings,
        r#"{"version":2,"values":{"vault_mcp.exclude":{"type":"string_list","value":["C:\\\\Notes\\\\Journal"]}}}"#,
    )
    .unwrap();
    assert!(LocalVault::from_settings(root.path(), Some(&settings)).is_err());
}

#[test]
fn local_memory_writes_never_overwrite_and_forget_preserves_trash() {
    let root = TestDir::new("vault-memory-writes");
    let vault = LocalVault::new(root.path()).unwrap();
    let first = vault
        .remember("repeatable fact", &CancelToken::new())
        .unwrap();
    let second = vault
        .remember("repeatable fact", &CancelToken::new())
        .unwrap();
    assert!(first.verified && second.verified);
    assert_ne!(first.rel_path, second.rel_path);
    let first_path = root.path().join(&first.rel_path);
    let second_path = root.path().join(&second.rel_path);
    assert!(fs::read_to_string(&first_path)
        .unwrap()
        .contains("repeatable fact"));
    assert!(fs::read_to_string(&second_path)
        .unwrap()
        .contains("repeatable fact"));

    let trash = root.path().join(".trash");
    fs::create_dir(&trash).unwrap();
    let second_name = Path::new(&second.rel_path).file_name().unwrap();
    let existing_trash = trash.join(second_name);
    fs::write(&existing_trash, b"do-not-overwrite").unwrap();
    let forgotten = vault.forget(&CancelToken::new()).unwrap();
    let new_trash = root.path().join(forgotten.trash_path.as_ref().unwrap());
    assert!(forgotten.verified);
    assert_ne!(new_trash, existing_trash);
    assert!(!second_path.exists());
    assert!(first_path.exists());
    assert_eq!(fs::read(&existing_trash).unwrap(), b"do-not-overwrite");
    assert!(fs::read_to_string(&new_trash)
        .unwrap()
        .contains("repeatable fact"));
    assert!(matches!(
        vault.forget(&CancelToken::new()),
        Err(CoreError::InvalidInput(_))
    ));

    let before = snapshot(root.path());
    assert!(matches!(
        vault.remember("token: abcdefgh", &CancelToken::new()),
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        vault.remember("two\nlines", &CancelToken::new()),
        Err(CoreError::InvalidArguments(_))
    ));
    let excluded = LocalVault::with_excludes(root.path(), &["Inbox/".to_string()]).unwrap();
    assert!(matches!(
        excluded.remember("must not be saved", &CancelToken::new()),
        Err(CoreError::PermissionDenied(_))
    ));
    assert_eq!(snapshot(root.path()), before);
}

#[test]
fn local_today_reads_only_included_tagged_notes_without_writing() {
    let root = TestDir::new("vault-memory-today");
    write_note(
        root.path(),
        "TodayFront.md",
        "---\ntags: [today]\n---\n# Front\nfrontmatter-marker\n",
    );
    write_note(
        root.path(),
        "TodayInline.md",
        "# Inline\nremember #today inline-marker\n",
    );
    write_note(
        root.path(),
        "TodayCode.md",
        "# Code\n`#today` code-marker\n",
    );
    write_note(
        root.path(),
        "Private/Today.md",
        "# Private\n#today private-marker\n",
    );
    write_note(
        root.path(),
        "OptedToday.md",
        "---\nai: false\n---\n# Opted\n#today opted-marker\n",
    );
    write_note(root.path(), "Plain.md", "# Plain\nno tag\n");
    let vault = LocalVault::new(root.path()).unwrap();
    let before = snapshot(root.path());

    let notes = vault.today(&CancelToken::new()).unwrap();

    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].rel_path, "TodayFront.md");
    assert_eq!(notes[1].rel_path, "TodayInline.md");
    let response = format!("{notes:?}");
    assert!(!response.contains("code-marker"));
    assert!(!response.contains("private-marker"));
    assert!(!response.contains("opted-marker"));
    assert_eq!(snapshot(root.path()), before);
}

#[test]
fn local_daily_missing_files_are_empty_and_create_nothing() {
    let root = TestDir::new("vault-memory-daily");
    let data_dir = root.path().join("missing-data");
    let config = DailyConfig {
        data_dir: data_dir.clone(),
        notes_root: root.path().join("missing-notes"),
    };
    let daily = LocalDaily::new(config);
    let before = snapshot(root.path());

    let brief = daily.today(&CancelToken::new()).unwrap();

    assert!(brief.entries.is_empty());
    assert!(!brief.synthetic);
    assert!(!data_dir.exists());
    assert_eq!(snapshot(root.path()), before);
}

#[test]
fn real_adapters_complete_the_confirmed_memory_and_brief_flow() {
    let root = TestDir::new("vault-memory-real-flow");
    let vault_root = root.path().join("vault");
    fs::create_dir(&vault_root).unwrap();
    let daily_data = root.path().join("daily-data");
    let vault = LocalVault::new(&vault_root).unwrap();
    let daily = LocalDaily::new(DailyConfig {
        data_dir: daily_data.clone(),
        notes_root: root.path().join("daily-notes"),
    });
    let adapters = ToolAdapters::default()
        .with_vault(Arc::new(vault))
        .with_daily(Arc::new(daily));
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();

    let pending = core
        .handle_text("remember this integratedmarker #today", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(!vault_root.join("Inbox").exists());
    let saved = core.handle_text("yes", &CancelToken::new()).unwrap();
    let execution = saved.execution.as_ref().unwrap();
    assert_eq!(execution.verification.status, VerificationStatus::Verified);
    let rel_path = execution.result.data["receipt"]["rel_path"]
        .as_str()
        .unwrap()
        .to_string();
    let saved_path = vault_root.join(&rel_path);
    assert!(saved_path.exists());

    let topic = core
        .handle_text(
            "what do you know about integratedmarker",
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(
        topic.execution.as_ref().unwrap().verification.status,
        VerificationStatus::Verified
    );
    assert!(topic.response.contains("integratedmarker #today"));
    assert!(topic.response.contains(&rel_path));

    let before_brief = snapshot(root.path());
    let brief = core
        .handle_text("morning brief?", &CancelToken::new())
        .unwrap();
    assert_eq!(
        brief.execution.as_ref().unwrap().verification.status,
        VerificationStatus::Verified
    );
    assert!(brief
        .response
        .contains("No Calendar events or Clock alarms are scheduled today."));
    assert!(brief.response.contains(&rel_path));
    assert!(!daily_data.exists());
    assert_eq!(snapshot(root.path()), before_brief);

    let pending = core
        .handle_text("forget that?", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(saved_path.exists());
    let forgotten = core.handle_text("yes", &CancelToken::new()).unwrap();
    let execution = forgotten.execution.as_ref().unwrap();
    assert_eq!(execution.verification.status, VerificationStatus::Verified);
    let trash_path = execution.result.data["receipt"]["trash_path"]
        .as_str()
        .unwrap();
    assert!(!saved_path.exists());
    assert!(vault_root.join(trash_path).exists());

    let log = core.action_log();
    assert!(log.contains("[Notepad] remembered in vault Inbox."));
    assert!(log.contains("[Notepad] answered from vault notes."));
    assert!(log.contains("[Daily] morning brief completed."));
    assert!(log.contains("[Notepad] moved note to .trash."));
    assert!(!log.contains("integratedmarker"));
}

#[cfg(unix)]
#[test]
fn memory_writes_reject_symlinked_inbox_and_trash() {
    use std::os::unix::fs::symlink;

    let root = TestDir::new("vault-memory-symlinks");
    let outside = TestDir::new("vault-memory-outside");
    symlink(outside.path(), root.path().join("Inbox")).unwrap();
    let vault = LocalVault::new(root.path()).unwrap();
    assert!(matches!(
        vault.remember("fact", &CancelToken::new()),
        Err(CoreError::PermissionDenied(_))
    ));
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);

    fs::remove_file(root.path().join("Inbox")).unwrap();
    fs::create_dir(root.path().join("Inbox")).unwrap();
    let saved = vault.remember("fact", &CancelToken::new()).unwrap();
    symlink(outside.path(), root.path().join(".trash")).unwrap();
    assert!(matches!(
        vault.forget(&CancelToken::new()),
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(root.path().join(saved.rel_path).exists());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}
