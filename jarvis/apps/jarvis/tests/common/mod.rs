#![allow(dead_code)]

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use jarvis_core::{Language, ModelRequest, ModelRole, ModelSpec, PermissionPolicy, ResourceBudget};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

pub struct TestDir {
    path: PathBuf,
}

impl TestDir {
    pub fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "jarvis-core-{label}-{}-{nonce}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create test directory");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.path.join(name);
        fs::write(&path, contents).expect("write test file");
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn policy(root: &Path, write: bool, launch: bool) -> PermissionPolicy {
    let mut policy = PermissionPolicy::default();
    policy.allow_root(root.to_path_buf());
    policy.set_write_enabled(write);
    policy.set_launch_enabled(launch);
    policy
}

pub fn model_spec(id: &str, role: ModelRole, resident_bytes: u64) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        role,
        estimated_resident_bytes: resident_bytes,
        estimated_dedicated_vram_bytes: 0,
        estimated_shared_vram_bytes: 0,
        context_tokens: 2048,
    }
}

pub fn model_request(input: &str) -> ModelRequest {
    ModelRequest {
        system_prompt: "test".to_string(),
        input: input.to_string(),
        language: Language::English,
        context: Vec::new(),
        tools: Vec::new(),
        max_output_bytes: 16 * 1024,
        allow_escalation: false,
    }
}

pub fn budget(resident_bytes: u64) -> ResourceBudget {
    ResourceBudget {
        private_resident_bytes: resident_bytes,
        shared_resident_bytes: u64::MAX,
        resident_bytes,
        private_commit_bytes: u64::MAX,
        virtual_bytes: u64::MAX,
        dedicated_vram_bytes: u64::MAX,
        shared_vram_bytes: u64::MAX,
        total_vram_bytes: u64::MAX,
    }
}
