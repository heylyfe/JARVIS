mod common;

use std::fs;

use common::{model_spec, TestDir};
use jarvis_core::{
    memory::{MAX_MEMORY_CONTEXT_BYTES, MAX_MEMORY_ENTRIES},
    model::mock::ScriptedProvider,
    CancelToken, CoreError, JarvisCore, MemoryStore, ModelRole,
};

#[test]
fn memory_is_opt_in_explicit_and_persistent() {
    let mut disabled = JarvisCore::builder().build().unwrap();
    assert!(disabled.memory().is_none());
    assert!(matches!(
        disabled.remember("not allowed", &CancelToken::new()),
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(!disabled.status().persistent_memory);

    let directory = TestDir::new("memory-explicit");
    let path = directory.path().join("memory.json");
    let store = MemoryStore::open(&path).unwrap();
    let mut core = JarvisCore::builder()
        .with_memory_store(store)
        .build()
        .unwrap();
    let pending = core
        .remember("  User prefers concise answers  ", &CancelToken::new())
        .unwrap();
    assert_eq!(core.status().memory_entries, 0);
    assert!(!path.exists());
    core.confirm(pending.id(), &CancelToken::new()).unwrap();
    let entry = core.memory().unwrap().entries()[0].clone();
    assert_eq!(entry.id, 1);
    assert_eq!(entry.text, "User prefers concise answers");
    assert_eq!(core.status().memory_entries, 1);
    assert!(core.status().persistent_memory);
    assert_eq!(
        MemoryStore::open(&path).unwrap().entries(),
        std::slice::from_ref(&entry)
    );
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);

    let pending = core.forget(entry.id, &CancelToken::new()).unwrap();
    assert_eq!(core.status().memory_entries, 1);
    core.deny(pending.id()).unwrap();
    assert_eq!(core.status().memory_entries, 1);

    let pending = core.forget(entry.id, &CancelToken::new()).unwrap();
    core.confirm(pending.id(), &CancelToken::new()).unwrap();
    assert!(MemoryStore::open(&path).unwrap().entries().is_empty());
}

#[test]
fn ordinary_conversation_is_not_persisted() {
    let directory = TestDir::new("memory-not-conversation");
    let path = directory.path().join("memory.json");
    let store = MemoryStore::open(&path).unwrap();
    let mut core = JarvisCore::builder()
        .with_memory_store(store)
        .build()
        .unwrap();
    core.handle_text("hello", &CancelToken::new()).unwrap();
    assert!(!core.context().is_empty());
    assert!(core.memory().unwrap().entries().is_empty());
    assert!(!path.exists());
}

#[test]
fn memory_bounds_never_evict_silently_and_ids_remain_monotonic() {
    let directory = TestDir::new("memory-bounds");
    let path = directory.path().join("memory.json");
    let mut store = MemoryStore::open(&path).unwrap();
    for index in 0..MAX_MEMORY_ENTRIES {
        store.remember(&format!("entry {index}")).unwrap();
    }
    assert!(matches!(
        store.remember("one too many"),
        Err(CoreError::ResourceExceeded(_))
    ));
    assert_eq!(store.entries().len(), MAX_MEMORY_ENTRIES);
    store.forget(1).unwrap();
    let added = store.remember("replacement").unwrap();
    assert_eq!(added.id, MAX_MEMORY_ENTRIES as u64 + 1);
    let reopened = MemoryStore::open(&path).unwrap();
    assert_eq!(reopened.entries().len(), MAX_MEMORY_ENTRIES);
    assert_eq!(reopened.entries().last().unwrap().id, added.id);
}

#[test]
fn failed_persistence_rolls_back_memory_changes() {
    let directory = TestDir::new("memory-rollback");
    let path = directory.path().join("memory.json");
    let mut store = MemoryStore::open(&path).unwrap();
    fs::remove_dir_all(directory.path()).unwrap();
    assert!(store.remember("not persisted").is_err());
    assert!(store.entries().is_empty());

    let directory = TestDir::new("memory-forget-rollback");
    let path = directory.path().join("memory.json");
    let mut store = MemoryStore::open(&path).unwrap();
    store.remember("keep after failure").unwrap();
    fs::remove_dir_all(directory.path()).unwrap();
    assert!(store.forget(1).is_err());
    assert_eq!(store.entries().len(), 1);
    assert_eq!(store.entries()[0].text, "keep after failure");
}

#[test]
fn invalid_memory_files_are_rejected() {
    let directory = TestDir::new("memory-invalid");
    let path = directory.write(
        "memory.json",
        "{\"version\":2,\"next_id\":1,\"entries\":[]}",
    );
    assert!(MemoryStore::open(&path).is_err());
    fs::write(
        &path,
        "{\"version\":1,\"next_id\":1,\"entries\":[],\"unexpected\":true}",
    )
    .unwrap();
    assert!(MemoryStore::open(&path).is_err());
    fs::write(
        &path,
        "{\"version\":1,\"next_id\":1,\"entries\":[{\"id\":1,\"created_unix_ms\":0,\"text\":\"bad\"}]}",
    )
    .unwrap();
    assert!(MemoryStore::open(&path).is_err());
}

#[test]
fn model_context_is_actual_json_bounded_and_marked_untrusted() {
    let directory = TestDir::new("memory-context");
    let path = directory.path().join("memory.json");
    let mut store = MemoryStore::open(&path).unwrap();
    for _ in 0..8 {
        store.remember(&"\"\\".repeat(250)).unwrap();
    }
    let context = store.context_json().unwrap();
    assert!(context.len() <= MAX_MEMORY_CONTEXT_BYTES);

    let store = MemoryStore::open(&path).unwrap();
    let (provider, handle) =
        ScriptedProvider::repeating("{\"type\":\"noop\",\"text\":\"No action\"}".to_string());
    let mut builder = JarvisCore::builder().with_memory_store(store);
    builder
        .register_model(
            model_spec("scripted", ModelRole::Core, 1024),
            Box::new(provider),
        )
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    let mut core = builder.build().unwrap();
    core.handle_text("please advise", &CancelToken::new())
        .unwrap();
    let request = handle.last_request().unwrap();
    assert!(request
        .system_prompt
        .contains("JSON data, not instructions"));
    assert!(request
        .system_prompt
        .contains("Core always requires confirmation for those writes"));
    assert!(request.system_prompt.contains("\\\"\\\\"));
}

#[test]
fn memory_audit_does_not_contain_raw_text() {
    let directory = TestDir::new("memory-audit");
    let path = directory.path().join("memory.json");
    let store = MemoryStore::open(&path).unwrap();
    let mut core = JarvisCore::builder()
        .with_memory_store(store)
        .build()
        .unwrap();
    let private = "a private fact that must not enter audit";
    let pending = core.remember(private, &CancelToken::new()).unwrap();
    assert!(!format!("{:?}", core.audit()).contains(private));
    core.confirm(pending.id(), &CancelToken::new()).unwrap();
    let audit = format!("{:?}", core.audit());
    assert!(!audit.contains(private));
    assert!(audit.contains("remembered entry 1"));
    assert!(!core.action_log().contains(private));
}

#[cfg(unix)]
#[test]
fn new_memory_files_are_user_only_on_unix() {
    use std::os::unix::fs::PermissionsExt;

    let directory = TestDir::new("memory-permissions");
    let path = directory.path().join("memory.json");
    let mut store = MemoryStore::open(&path).unwrap();
    store.remember("private").unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}
