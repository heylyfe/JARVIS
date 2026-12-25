use settings::{
    BackendError, BackendKind, ChangeKind, Consent, MemoryPersistence, Persistence,
    PersistenceError, PersistenceStatus, PersistentState, Privilege, Registry, SafetyClass,
    SettingRule, SettingSchema, SettingValue, SettingsBackend, SettingsError, SettingsProvider,
    SettingsStore,
};
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
struct WriteCall {
    key: String,
    value: SettingValue,
    privileged: bool,
}

#[derive(Clone, Debug)]
struct FakeBackend {
    kind: BackendKind,
    values: BTreeMap<String, SettingValue>,
    reads: usize,
    writes: Vec<WriteCall>,
    read_back_overrides: VecDeque<Option<SettingValue>>,
    remove_after_write: bool,
}

impl FakeBackend {
    fn new(kind: BackendKind) -> Self {
        Self {
            kind,
            values: BTreeMap::new(),
            reads: 0,
            writes: Vec::new(),
            read_back_overrides: VecDeque::new(),
            remove_after_write: false,
        }
    }

    fn with_value(mut self, key: &str, value: SettingValue) -> Self {
        self.values.insert(key.to_owned(), value);
        self
    }

    fn with_read_back(mut self, value: SettingValue) -> Self {
        self.read_back_overrides.push_back(Some(value));
        self
    }

    fn with_read_back_schedule(
        mut self,
        values: impl IntoIterator<Item = Option<SettingValue>>,
    ) -> Self {
        self.read_back_overrides = values.into_iter().collect();
        self
    }
}

impl SettingsBackend for FakeBackend {
    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn read(&mut self, key: &str) -> Result<Option<SettingValue>, BackendError> {
        self.reads += 1;
        Ok(self.values.get(key).cloned())
    }

    fn write(
        &mut self,
        key: &str,
        value: &SettingValue,
        privileged: bool,
    ) -> Result<(), BackendError> {
        self.writes.push(WriteCall {
            key: key.to_owned(),
            value: value.clone(),
            privileged,
        });
        if self.remove_after_write {
            self.values.remove(key);
        } else {
            let actual = self
                .read_back_overrides
                .pop_front()
                .flatten()
                .unwrap_or_else(|| value.clone());
            self.values.insert(key.to_owned(), actual);
        }
        Ok(())
    }
}

struct Provider(Vec<SettingSchema>);

impl SettingsProvider for Provider {
    fn settings(&self) -> Vec<SettingSchema> {
        self.0.clone()
    }
}

struct FailingPersistence;

impl Persistence for FailingPersistence {
    fn load(&mut self) -> Result<Option<PersistentState>, PersistenceError> {
        Ok(None)
    }

    fn save(&mut self, _state: &PersistentState) -> Result<(), PersistenceError> {
        Err(PersistenceError::new("injected save failure"))
    }
}

fn boolean_schema(key: &str, default: bool) -> SettingSchema {
    SettingSchema::new(key, SettingValue::Bool(default), SettingRule::Boolean).unwrap()
}

fn integer_schema(key: &str, default: i64, min: i64, max: i64) -> SettingSchema {
    SettingSchema::new(
        key,
        SettingValue::Integer(default),
        SettingRule::Integer {
            min: Some(min),
            max: Some(max),
        },
    )
    .unwrap()
}

fn choice_schema(key: &str, default: &str, options: &[&str]) -> SettingSchema {
    SettingSchema::new(
        key,
        SettingValue::from(default),
        SettingRule::Choice {
            options: options.iter().map(|option| (*option).to_owned()).collect(),
        },
    )
    .unwrap()
}

fn registry(schemas: Vec<SettingSchema>) -> Registry {
    let mut registry = Registry::new();
    for schema in schemas {
        registry.register(schema).unwrap();
    }
    registry
}

fn open_store(
    schemas: Vec<SettingSchema>,
    backend: FakeBackend,
) -> SettingsStore<FakeBackend, MemoryPersistence> {
    SettingsStore::open(registry(schemas), backend, MemoryPersistence::new()).unwrap()
}

fn assert_untouched(backend: &FakeBackend) {
    assert_eq!(backend.reads, 0);
    assert!(backend.writes.is_empty());
}

fn temporary_directory(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("settings-{name}-{}-{nonce}", std::process::id()))
}

#[test]
fn provider_registers_typed_settings_and_reads_defaults() {
    let provider = Provider(vec![
        boolean_schema("explorer.show_hidden", false),
        integer_schema("explorer.icon_size", 32, 16, 64),
        choice_schema("appearance.theme", "system", &["system", "light", "dark"]),
    ]);
    let mut registry = Registry::new();
    registry.register_provider(&provider).unwrap();
    assert_eq!(registry.len(), 3);

    let mut store = SettingsStore::open(
        registry,
        FakeBackend::new(BackendKind::AppPreferences),
        MemoryPersistence::new(),
    )
    .unwrap();
    assert_eq!(
        store.get("explorer.show_hidden").unwrap(),
        SettingValue::Bool(false)
    );
    assert_eq!(
        store.get("explorer.icon_size").unwrap(),
        SettingValue::Integer(32)
    );
    assert_eq!(
        store.get("appearance.theme").unwrap(),
        SettingValue::from("system")
    );
}

#[test]
fn invalid_schema_and_duplicate_registration_are_rejected() {
    assert!(SettingSchema::new(
        "explorer.bad_default",
        SettingValue::Integer(1),
        SettingRule::Boolean
    )
    .is_err());
    assert!(SettingSchema::new(
        "explorer.bad_range",
        SettingValue::Integer(1),
        SettingRule::Integer {
            min: Some(2),
            max: Some(1)
        }
    )
    .is_err());
    assert!(SettingSchema::new(
        "Explorer.InvalidKey",
        SettingValue::Bool(false),
        SettingRule::Boolean
    )
    .is_err());

    let mut registry = Registry::new();
    registry
        .register(boolean_schema("explorer.show_hidden", false))
        .unwrap();
    assert!(registry
        .register(boolean_schema("explorer.show_hidden", true))
        .is_err());
}

#[test]
fn validation_happens_before_any_backend_access() {
    let mut store = open_store(
        vec![
            integer_schema("explorer.icon_size", 32, 16, 64),
            choice_schema("appearance.theme", "system", &["system", "dark"]),
        ],
        FakeBackend::new(BackendKind::AppPreferences),
    );

    assert!(matches!(
        store.set(
            "explorer.icon_size",
            SettingValue::Integer(65),
            Consent::NotGranted
        ),
        Err(SettingsError::Validation(_))
    ));
    assert!(matches!(
        store.set(
            "explorer.icon_size",
            SettingValue::Bool(true),
            Consent::NotGranted
        ),
        Err(SettingsError::Validation(_))
    ));
    assert!(matches!(
        store.set(
            "appearance.theme",
            SettingValue::from("blue"),
            Consent::NotGranted
        ),
        Err(SettingsError::Validation(_))
    ));
    assert!(matches!(
        store.set(
            "missing.setting",
            SettingValue::Bool(true),
            Consent::NotGranted
        ),
        Err(SettingsError::UnknownSetting(_))
    ));
    assert_untouched(store.backend());
}

#[test]
fn protected_security_settings_are_never_touched() {
    let keys = [
        "windows.defender.real_time",
        "windows.secure_boot.enabled",
        "windows.tpm.enabled",
        "windows.update.enabled",
        "game.protected",
    ];
    let schemas = keys
        .iter()
        .map(|key| {
            let schema = boolean_schema(key, false);
            if *key == "game.protected" {
                schema.with_safety(SafetyClass::ProtectedSecurity)
            } else {
                schema
            }
        })
        .collect();
    let mut store = open_store(schemas, FakeBackend::new(BackendKind::AppPreferences));

    for key in keys {
        assert!(matches!(
            store.set(key, SettingValue::Bool(true), Consent::Granted),
            Err(SettingsError::ProtectedSetting(_))
        ));
        assert!(matches!(
            store.get(key),
            Err(SettingsError::ProtectedSetting(_))
        ));
    }
    assert_untouched(store.backend());
    assert!(store.history().is_empty());
}

#[test]
fn windows_preferences_need_their_own_backend_and_leave_protected_keys_alone() {
    let schema = |key| boolean_schema(key, false).with_safety(SafetyClass::WindowsPreference);
    let key = "windows.taskbar.seconds";
    let on = || SettingValue::Bool(true);

    let backend = FakeBackend::new(BackendKind::WindowsPreferences);
    let mut store = open_store(vec![schema(key), schema("windows.update.enabled")], backend);
    assert!(store
        .set(key, on(), Consent::NotGranted)
        .unwrap()
        .is_success());
    assert!(matches!(
        store.set("windows.update.enabled", on(), Consent::Granted),
        Err(SettingsError::ProtectedSetting(_))
    ));
    assert_eq!(store.backend().writes.len(), 1);

    let backend = FakeBackend::new(BackendKind::AppPreferences);
    let mut store = open_store(vec![schema(key)], backend);
    assert!(store.set(key, on(), Consent::NotGranted).is_err());
    assert_untouched(store.backend());
}

#[test]
fn unsupported_registry_and_mismatched_backends_fail_closed() {
    let mut unsupported = open_store(
        vec![boolean_schema("explorer.unsupported", false).with_safety(SafetyClass::Unsupported)],
        FakeBackend::new(BackendKind::AppPreferences),
    );
    assert!(matches!(
        unsupported.set(
            "explorer.unsupported",
            SettingValue::Bool(true),
            Consent::NotGranted
        ),
        Err(SettingsError::UnsupportedSetting(_))
    ));
    assert_untouched(unsupported.backend());

    let mut registry_backend = open_store(
        vec![boolean_schema("explorer.show_hidden", false)],
        FakeBackend::new(BackendKind::Registry),
    );
    assert!(matches!(
        registry_backend.set(
            "explorer.show_hidden",
            SettingValue::Bool(true),
            Consent::NotGranted
        ),
        Err(SettingsError::RegistryBackend(_))
    ));
    assert_untouched(registry_backend.backend());

    let mut wrong_system_backend = open_store(
        vec![boolean_schema("system.game_mode", false).with_safety(SafetyClass::SupportedSystem)],
        FakeBackend::new(BackendKind::AppPreferences),
    );
    assert!(matches!(
        wrong_system_backend.set(
            "system.game_mode",
            SettingValue::Bool(true),
            Consent::Granted
        ),
        Err(SettingsError::BackendMismatch { .. })
    ));
    assert_untouched(wrong_system_backend.backend());

    let mut wrong_app_backend = open_store(
        vec![boolean_schema("explorer.show_hidden", false)],
        FakeBackend::new(BackendKind::SupportedSystemApi),
    );
    assert!(matches!(
        wrong_app_backend.set(
            "explorer.show_hidden",
            SettingValue::Bool(true),
            Consent::NotGranted
        ),
        Err(SettingsError::BackendMismatch { .. })
    ));
    assert_untouched(wrong_app_backend.backend());
}

#[test]
fn privileged_set_and_undo_each_require_consent() {
    let schema = boolean_schema("system.game_mode", false)
        .with_safety(SafetyClass::SupportedSystem)
        .with_privilege(Privilege::Required);
    let mut store = open_store(
        vec![schema],
        FakeBackend::new(BackendKind::SupportedSystemApi),
    );

    assert!(matches!(
        store.set(
            "system.game_mode",
            SettingValue::Bool(true),
            Consent::NotGranted
        ),
        Err(SettingsError::ConsentRequired(_))
    ));
    assert_untouched(store.backend());

    let applied = store
        .set(
            "system.game_mode",
            SettingValue::Bool(true),
            Consent::Granted,
        )
        .unwrap();
    assert!(applied.is_success());
    assert_eq!(store.backend().writes.len(), 1);
    assert!(store.backend().writes[0].privileged);
    let reads_after_set = store.backend().reads;

    assert!(matches!(
        store.undo_last(Consent::NotGranted),
        Err(SettingsError::ConsentRequired(_))
    ));
    assert_eq!(store.backend().reads, reads_after_set);
    assert_eq!(store.backend().writes.len(), 1);

    let undone = store.undo_last(Consent::Granted).unwrap().unwrap();
    assert_eq!(undone.actual_value, SettingValue::Bool(false));
    assert_eq!(store.backend().writes.len(), 2);
    assert!(store.backend().writes[1].privileged);
    assert_eq!(store.history().len(), 2);
    assert_eq!(store.history()[0].kind, ChangeKind::Set);
    assert_eq!(store.history()[1].kind, ChangeKind::Undo);
    assert_eq!(store.history()[1].undoes, Some(1));
    assert_eq!(store.history()[1].previous_value, SettingValue::Bool(true));
    assert_eq!(
        store.history()[1].requested_value,
        SettingValue::Bool(false)
    );
    assert_eq!(store.history()[1].actual_value, SettingValue::Bool(false));
}

#[test]
fn apply_records_and_persists_previous_requested_and_actual_values() {
    let mut store = open_store(
        vec![boolean_schema("explorer.show_hidden", false)],
        FakeBackend::new(BackendKind::AppPreferences),
    );
    let report = store
        .set(
            "explorer.show_hidden",
            SettingValue::Bool(true),
            Consent::NotGranted,
        )
        .unwrap();

    assert_eq!(report.change_id, Some(1));
    assert_eq!(report.previous_value, SettingValue::Bool(false));
    assert_eq!(report.requested_value, SettingValue::Bool(true));
    assert_eq!(report.actual_value, SettingValue::Bool(true));
    assert!(report.matches_request);
    assert_eq!(report.persistence, PersistenceStatus::Saved);
    assert!(report.is_success());
    assert_eq!(
        store.state().values["explorer.show_hidden"],
        SettingValue::Bool(true)
    );
    assert_eq!(store.persistence().state(), Some(store.state()));
    assert_eq!(store.history().len(), 1);
    let description = store.history()[0].to_string();
    assert!(description.contains("set explorer.show_hidden: false -> true"));
    assert!(report.to_string().contains("saved"));
}

#[test]
fn read_back_divergence_is_reported_and_logged() {
    let backend =
        FakeBackend::new(BackendKind::AppPreferences).with_read_back(SettingValue::Integer(40));
    let mut store = open_store(
        vec![integer_schema("explorer.icon_size", 32, 16, 64)],
        backend,
    );
    let report = store
        .set(
            "explorer.icon_size",
            SettingValue::Integer(64),
            Consent::NotGranted,
        )
        .unwrap();

    assert_eq!(report.actual_value, SettingValue::Integer(40));
    assert_eq!(report.requested_value, SettingValue::Integer(64));
    assert!(!report.matches_request);
    assert!(!report.is_success());
    assert_eq!(
        store.state().values["explorer.icon_size"],
        SettingValue::Integer(40)
    );
    assert_eq!(store.history()[0].actual_value, SettingValue::Integer(40));
    assert_eq!(
        store.history()[0].requested_value,
        SettingValue::Integer(64)
    );
    assert!(!store.history()[0].actual_matches_request);
    assert!(store.history()[0].actual_valid);
    assert!(report.to_string().contains("requested 64"));
}

#[test]
fn invalid_read_back_is_visible_and_rejected_on_reopen() {
    let backend =
        FakeBackend::new(BackendKind::AppPreferences).with_read_back(SettingValue::Integer(100));
    let mut store = open_store(
        vec![integer_schema("explorer.icon_size", 32, 16, 64)],
        backend,
    );
    let report = store
        .set(
            "explorer.icon_size",
            SettingValue::Integer(48),
            Consent::NotGranted,
        )
        .unwrap();
    assert_eq!(report.actual_value, SettingValue::Integer(100));
    assert!(report.actual_error.is_some());
    assert!(!store.history()[0].actual_valid);

    let persisted = store.persistence().state().unwrap().clone();
    let reopened = SettingsStore::open(
        registry(vec![integer_schema("explorer.icon_size", 32, 16, 64)]),
        FakeBackend::new(BackendKind::AppPreferences),
        MemoryPersistence::with_state(persisted),
    );
    assert!(matches!(reopened, Err(SettingsError::Validation(_))));
}

#[test]
fn no_op_does_not_write_or_add_history() {
    let mut store = open_store(
        vec![boolean_schema("explorer.show_hidden", false)],
        FakeBackend::new(BackendKind::AppPreferences),
    );
    let report = store
        .set(
            "explorer.show_hidden",
            SettingValue::Bool(false),
            Consent::NotGranted,
        )
        .unwrap();
    assert_eq!(report.change_id, None);
    assert_eq!(report.persistence, PersistenceStatus::NotNeeded);
    assert_eq!(store.backend().reads, 1);
    assert!(store.backend().writes.is_empty());
    assert!(store.history().is_empty());
}

#[test]
fn undo_is_lifo_and_appends_without_rewriting_history() {
    let mut store = open_store(
        vec![
            boolean_schema("explorer.show_hidden", false),
            boolean_schema("explorer.compact_view", false),
        ],
        FakeBackend::new(BackendKind::AppPreferences),
    );
    store
        .set(
            "explorer.show_hidden",
            SettingValue::Bool(true),
            Consent::NotGranted,
        )
        .unwrap();
    store
        .set(
            "explorer.compact_view",
            SettingValue::Bool(true),
            Consent::NotGranted,
        )
        .unwrap();
    let first_record = store.history()[0].clone();

    let second_undo = store.undo_last(Consent::NotGranted).unwrap().unwrap();
    assert_eq!(second_undo.key, "explorer.compact_view");
    assert_eq!(second_undo.actual_value, SettingValue::Bool(false));
    let first_undo = store.undo_last(Consent::NotGranted).unwrap().unwrap();
    assert_eq!(first_undo.key, "explorer.show_hidden");
    assert_eq!(first_undo.actual_value, SettingValue::Bool(false));
    assert!(store.undo_last(Consent::NotGranted).unwrap().is_none());

    assert_eq!(store.history().len(), 4);
    assert_eq!(store.history()[0], first_record);
    assert_eq!(store.history()[2].undoes, Some(2));
    assert_eq!(store.history()[3].undoes, Some(1));
    assert!(store.history()[2].to_string().contains("undoes #2"));
    assert_eq!(
        store.state().values["explorer.show_hidden"],
        SettingValue::Bool(false)
    );
    assert_eq!(
        store.state().values["explorer.compact_view"],
        SettingValue::Bool(false)
    );
}

#[test]
fn divergent_change_can_be_undone() {
    let backend =
        FakeBackend::new(BackendKind::AppPreferences).with_read_back(SettingValue::Integer(40));
    let mut store = open_store(
        vec![integer_schema("explorer.icon_size", 32, 16, 64)],
        backend,
    );
    store
        .set(
            "explorer.icon_size",
            SettingValue::Integer(64),
            Consent::NotGranted,
        )
        .unwrap();

    let undo = store.undo_last(Consent::NotGranted).unwrap().unwrap();
    assert_eq!(undo.previous_value, SettingValue::Integer(40));
    assert_eq!(undo.requested_value, SettingValue::Integer(32));
    assert_eq!(undo.actual_value, SettingValue::Integer(32));
    assert!(undo.matches_request);
    assert_eq!(store.history().len(), 2);
    assert_eq!(store.history()[1].undoes, Some(1));
    assert!(store.undo_last(Consent::NotGranted).unwrap().is_none());
}

#[test]
fn invalid_actual_value_can_be_restored_and_failed_undo_remains_retryable() {
    let backend = FakeBackend::new(BackendKind::AppPreferences).with_read_back_schedule([
        Some(SettingValue::Integer(100)),
        None,
        None,
        Some(SettingValue::Integer(48)),
        None,
    ]);
    let mut store = open_store(
        vec![integer_schema("explorer.icon_size", 32, 16, 64)],
        backend,
    );
    store
        .set(
            "explorer.icon_size",
            SettingValue::Integer(48),
            Consent::NotGranted,
        )
        .unwrap();
    let restored = store.undo_last(Consent::NotGranted).unwrap().unwrap();
    assert_eq!(restored.actual_value, SettingValue::Integer(32));
    assert!(restored.is_success());

    store
        .set(
            "explorer.icon_size",
            SettingValue::Integer(48),
            Consent::NotGranted,
        )
        .unwrap();
    let set_id = store.history().last().unwrap().id;
    let failed_undo = store.undo_last(Consent::NotGranted).unwrap().unwrap();
    assert_eq!(failed_undo.requested_value, SettingValue::Integer(32));
    assert_eq!(failed_undo.actual_value, SettingValue::Integer(48));
    assert!(!failed_undo.matches_request);
    let retry = store.undo_last(Consent::NotGranted).unwrap().unwrap();
    assert_eq!(retry.actual_value, SettingValue::Integer(32));
    assert_eq!(retry.change_id, Some(set_id + 2));
    assert!(store.undo_last(Consent::NotGranted).unwrap().is_none());
}

#[test]
fn memory_persistence_reopen_preserves_values_and_history() {
    let schemas = || {
        vec![choice_schema(
            "appearance.theme",
            "system",
            &["system", "light", "dark"],
        )]
    };
    let mut store = open_store(schemas(), FakeBackend::new(BackendKind::AppPreferences));
    store
        .set(
            "appearance.theme",
            SettingValue::from("dark"),
            Consent::NotGranted,
        )
        .unwrap();
    let persisted = store.persistence().state().unwrap().clone();

    let backend = FakeBackend::new(BackendKind::AppPreferences)
        .with_value("appearance.theme", SettingValue::from("dark"));
    let mut reopened = SettingsStore::open(
        registry(schemas()),
        backend,
        MemoryPersistence::with_state(persisted),
    )
    .unwrap();
    assert_eq!(reopened.state(), store.state());
    assert_eq!(reopened.history(), store.history());
    assert_eq!(
        reopened.get("appearance.theme").unwrap(),
        SettingValue::from("dark")
    );
    let undo = reopened.undo_last(Consent::NotGranted).unwrap().unwrap();
    assert_eq!(undo.actual_value, SettingValue::from("system"));
}

#[test]
fn open_rejects_invalid_persisted_values() {
    let mut invalid = PersistentState::default();
    invalid
        .values
        .insert("explorer.icon_size".to_owned(), SettingValue::Integer(100));
    let result = SettingsStore::open(
        registry(vec![integer_schema("explorer.icon_size", 32, 16, 64)]),
        FakeBackend::new(BackendKind::AppPreferences),
        MemoryPersistence::with_state(invalid),
    );
    assert!(matches!(result, Err(SettingsError::Validation(_))));
}

#[test]
fn persistence_failure_still_reports_the_actual_result() {
    let mut store = SettingsStore::open(
        registry(vec![boolean_schema("explorer.show_hidden", false)]),
        FakeBackend::new(BackendKind::AppPreferences),
        FailingPersistence,
    )
    .unwrap();
    let report = store
        .set(
            "explorer.show_hidden",
            SettingValue::Bool(true),
            Consent::NotGranted,
        )
        .unwrap();
    assert_eq!(report.actual_value, SettingValue::Bool(true));
    assert!(report.matches_request);
    assert!(matches!(
        report.persistence,
        PersistenceStatus::Failed(ref message) if message.contains("injected save failure")
    ));
    assert!(!report.is_success());
    assert_eq!(store.history().len(), 1);
    assert!(report.to_string().contains("persistence failed"));
}

#[test]
fn missing_read_back_is_an_explicit_error() {
    let mut backend = FakeBackend::new(BackendKind::AppPreferences);
    backend.remove_after_write = true;
    let mut store = open_store(vec![boolean_schema("explorer.show_hidden", false)], backend);
    assert!(matches!(
        store.set(
            "explorer.show_hidden",
            SettingValue::Bool(true),
            Consent::NotGranted
        ),
        Err(SettingsError::MissingReadBack(_))
    ));
    assert!(store.history().is_empty());
}

#[test]
fn file_persistence_round_trips_and_rejects_corruption() {
    let directory = temporary_directory("file-round-trip");
    let path = directory.join("state.bin");
    let schemas = || {
        vec![
            integer_schema("explorer.icon_size", 32, -64, 64),
            SettingSchema::new(
                "explorer.label",
                SettingValue::from("default"),
                SettingRule::String {
                    max_length: Some(32),
                },
            )
            .unwrap(),
        ]
    };

    let expected = {
        let mut store = SettingsStore::open(
            registry(schemas()),
            FakeBackend::new(BackendKind::AppPreferences),
            settings::FilePersistence::new(&path),
        )
        .unwrap();
        store
            .set(
                "explorer.icon_size",
                SettingValue::Integer(-42),
                Consent::NotGranted,
            )
            .unwrap();
        store
            .set(
                "explorer.label",
                SettingValue::from("héllo 🦀"),
                Consent::NotGranted,
            )
            .unwrap();
        store.state().clone()
    };

    let backend = FakeBackend::new(BackendKind::AppPreferences)
        .with_value("explorer.icon_size", SettingValue::Integer(-42))
        .with_value("explorer.label", SettingValue::from("héllo 🦀"));
    let reopened = SettingsStore::open(
        registry(schemas()),
        backend,
        settings::FilePersistence::new(&path),
    )
    .unwrap();
    assert_eq!(reopened.state(), &expected);
    drop(reopened);

    fs::write(&path, b"broken").unwrap();
    let corrupted = SettingsStore::open(
        registry(schemas()),
        FakeBackend::new(BackendKind::AppPreferences),
        settings::FilePersistence::new(&path),
    );
    assert!(matches!(corrupted, Err(SettingsError::Persistence(_))));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn reset_to_default_repairs_an_invalid_stored_value() {
    let backend = FakeBackend::new(BackendKind::AppPreferences)
        .with_value("search.max_results", SettingValue::Integer(9999));
    let mut store = open_store(
        vec![integer_schema("search.max_results", 20, 1, 100)],
        backend,
    );

    // `set` refuses while the stored value is invalid.
    assert!(matches!(
        store.set(
            "search.max_results",
            SettingValue::Integer(30),
            Consent::NotGranted
        ),
        Err(SettingsError::InvalidBackendValue { .. })
    ));
    assert!(store.backend().writes.is_empty());

    let report = store
        .reset_to_default("search.max_results", Consent::NotGranted)
        .unwrap();
    assert!(report.is_success());
    assert_eq!(report.previous_value, SettingValue::Integer(9999));
    assert_eq!(report.actual_value, SettingValue::Integer(20));
    assert_eq!(
        store.get("search.max_results").unwrap(),
        SettingValue::Integer(20)
    );
    let record = &store.history()[0];
    assert_eq!(record.kind, ChangeKind::Set);
    assert_eq!(record.previous_value, SettingValue::Integer(9999));
    assert!(record.actual_matches_request && record.actual_valid);

    // Undo must not put the invalid value back.
    let writes = store.backend().writes.len();
    assert!(matches!(
        store.undo_last(Consent::NotGranted),
        Err(SettingsError::Validation(_))
    ));
    assert_eq!(store.backend().writes.len(), writes);
    assert_eq!(
        store.get("search.max_results").unwrap(),
        SettingValue::Integer(20)
    );
}

#[test]
fn reset_to_default_of_a_valid_value_can_be_undone() {
    let mut store = open_store(
        vec![choice_schema(
            "appearance.theme",
            "paper",
            &["paper", "sky"],
        )],
        FakeBackend::new(BackendKind::AppPreferences),
    );
    store
        .set("appearance.theme", "sky".into(), Consent::NotGranted)
        .unwrap();
    let reset = store
        .reset_to_default("appearance.theme", Consent::NotGranted)
        .unwrap();
    assert_eq!(reset.actual_value, SettingValue::from("paper"));
    let undone = store.undo_last(Consent::NotGranted).unwrap().unwrap();
    assert_eq!(undone.actual_value, SettingValue::from("sky"));
    assert_eq!(store.history()[2].undoes, reset.change_id);

    // Already at default: a no-op with no write and no history.
    store
        .reset_to_default("appearance.theme", Consent::NotGranted)
        .unwrap();
    let writes = store.backend().writes.len();
    let history = store.history().len();
    let noop = store
        .reset_to_default("appearance.theme", Consent::NotGranted)
        .unwrap();
    assert_eq!(noop.change_id, None);
    assert_eq!(store.backend().writes.len(), writes);
    assert_eq!(store.history().len(), history);
}

#[test]
fn reset_to_default_keeps_privilege_and_protection_rules() {
    let privileged = boolean_schema("system.game_mode", false)
        .with_safety(SafetyClass::SupportedSystem)
        .with_privilege(Privilege::Required);
    let backend = FakeBackend::new(BackendKind::SupportedSystemApi)
        .with_value("system.game_mode", SettingValue::Bool(true));
    let mut store = open_store(vec![privileged], backend);
    assert!(matches!(
        store.reset_to_default("system.game_mode", Consent::NotGranted),
        Err(SettingsError::ConsentRequired(_))
    ));
    assert_untouched(store.backend());
    let report = store
        .reset_to_default("system.game_mode", Consent::Granted)
        .unwrap();
    assert!(report.is_success());
    assert!(store.backend().writes[0].privileged);

    let mut protected = open_store(
        vec![
            boolean_schema("windows.defender.real_time", true),
            boolean_schema("game.anticheat", true).with_safety(SafetyClass::ProtectedSecurity),
            boolean_schema("explorer.unsupported", false).with_safety(SafetyClass::Unsupported),
        ],
        FakeBackend::new(BackendKind::AppPreferences),
    );
    for key in ["windows.defender.real_time", "game.anticheat"] {
        assert!(matches!(
            protected.reset_to_default(key, Consent::Granted),
            Err(SettingsError::ProtectedSetting(_))
        ));
    }
    assert!(matches!(
        protected.reset_to_default("explorer.unsupported", Consent::Granted),
        Err(SettingsError::UnsupportedSetting(_))
    ));
    assert!(matches!(
        protected.reset_to_default("explorer.missing", Consent::Granted),
        Err(SettingsError::UnknownSetting(_))
    ));
    assert_untouched(protected.backend());
}

#[test]
fn one_change_can_be_undone_but_never_over_a_newer_one() {
    let mut registry = Registry::new();
    for key in ["app.first", "app.second"] {
        registry
            .register(
                SettingSchema::new(
                    key,
                    SettingValue::Integer(0),
                    SettingRule::Integer {
                        min: None,
                        max: None,
                    },
                )
                .unwrap(),
            )
            .unwrap();
    }
    let mut store = SettingsStore::open(
        registry,
        FakeBackend::new(BackendKind::AppPreferences),
        MemoryPersistence::new(),
    )
    .unwrap();
    let mut set = |key: &str, value: i64| {
        store
            .set(key, value.into(), Consent::NotGranted)
            .unwrap()
            .change_id
            .unwrap()
    };
    let (first, second, newer) = (
        set("app.first", 1),
        set("app.second", 1),
        set("app.second", 2),
    );
    assert!(matches!(
        store.undo(second, Consent::NotGranted),
        Err(SettingsError::NewerChange(_))
    ));
    store.undo(first, Consent::NotGranted).unwrap();
    assert_eq!(store.get("app.first").unwrap(), SettingValue::Integer(0));
    assert_eq!(store.get("app.second").unwrap(), SettingValue::Integer(2));
    store.undo(newer, Consent::NotGranted).unwrap();
    store.undo(second, Consent::NotGranted).unwrap();
    assert!(store.undo(second, Consent::NotGranted).is_err());
    assert_eq!(store.open_changes().count(), 0);
}

#[test]
fn a_change_made_by_another_app_is_noticed_once_and_can_be_undone() {
    let mut registry = Registry::new();
    registry
        .register(
            SettingSchema::new("app.sound", SettingValue::Bool(true), SettingRule::Boolean)
                .unwrap(),
        )
        .unwrap();
    let backend = FakeBackend::new(BackendKind::AppPreferences)
        .with_value("app.sound", SettingValue::Bool(false));
    let mut store = SettingsStore::open(registry, backend, MemoryPersistence::new()).unwrap();
    assert_eq!(store.record_outside_changes().unwrap(), 1);
    assert_eq!(store.record_outside_changes().unwrap(), 0);
    let id = store.open_changes().next().unwrap().id;
    store.undo(id, Consent::NotGranted).unwrap();
    assert_eq!(store.get("app.sound").unwrap(), SettingValue::Bool(true));
    assert_eq!(store.record_outside_changes().unwrap(), 0);
}
