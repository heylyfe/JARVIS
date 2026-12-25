#![allow(dead_code)]

use daily_core::app::Config;
use daily_core::clock::ClockNow;
use notifications_core::settings::default_config;
use notifications_core::{
    FakeBackend, FixedActivity, FixedPresence, Notifier, PolicyState, SystemPresence,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

pub struct TestDir {
    path: PathBuf,
}

impl TestDir {
    pub fn new(name: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("daily-{name}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub fn notifier() -> Notifier<FakeBackend> {
    notifier_with_backend(FakeBackend::default())
}

pub fn notifier_with_backend(backend: FakeBackend) -> Notifier<FakeBackend> {
    Notifier::new(
        default_config(),
        backend,
        Box::new(FixedActivity(PolicyState::Normal)),
        Box::new(FixedPresence(SystemPresence::Available)),
    )
}

pub fn at(unix_ms: u64) -> ClockNow {
    ClockNow {
        unix_ms,
        local_minute: 12 * 60,
    }
}

pub fn config(root: &Path) -> Config {
    Config {
        data_dir: root.join("data"),
        notes_root: root.join("vault").join("Sticky Notes"),
    }
}
