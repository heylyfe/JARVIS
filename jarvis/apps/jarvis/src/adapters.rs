use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    cancellation::CancelToken,
    error::{CoreError, Result},
    security::display_path,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub path: Option<PathBuf>,
    pub synthetic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MonitorMetric {
    Cpu,
    Memory,
    Gpu,
}

impl MonitorMetric {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Gpu => "gpu",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonitorSample {
    pub metric: MonitorMetric,
    pub value: f64,
    pub unit: String,
    pub captured_unix_ms: u64,
    pub synthetic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchReceipt {
    pub detail: String,
    pub synthetic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultSearchHit {
    pub title: String,
    pub rel_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultNote {
    pub title: String,
    pub rel_path: String,
    pub excerpt: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultNoteReceipt {
    pub title: String,
    pub rel_path: String,
    pub trash_path: Option<String>,
    pub content_bytes: usize,
    pub verified: bool,
    pub synthetic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DailyEntryKind {
    Event,
    Alarm,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyEntry {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub kind: DailyEntryKind,
    pub start_unix_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyBrief {
    pub entries: Vec<DailyEntry>,
    pub synthetic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EchoReceipt {
    pub task_id: String,
    pub outcome: Option<String>,
    pub synthetic: bool,
}

pub trait SearchPort: Send + Sync {
    fn search(&self, query: &str, limit: usize, cancel: &CancelToken) -> Result<Vec<SearchResult>>;

    fn is_synthetic(&self) -> bool {
        false
    }
}

pub trait MonitorPort: Send + Sync {
    fn latest(&self, metric: MonitorMetric, cancel: &CancelToken) -> Result<MonitorSample>;

    fn is_synthetic(&self) -> bool {
        false
    }
}

pub trait LauncherPort: Send + Sync {
    fn open(&self, path: &Path, cancel: &CancelToken) -> Result<LaunchReceipt>;

    fn is_synthetic(&self) -> bool {
        false
    }
}

pub trait VaultPort: Send + Sync {
    fn search(
        &self,
        query: &str,
        limit: usize,
        cancel: &CancelToken,
    ) -> Result<Vec<VaultSearchHit>>;

    fn remember(&self, _fact: &str, _cancel: &CancelToken) -> Result<VaultNoteReceipt> {
        Err(CoreError::ToolUnavailable(
            "Vault memory writes are not connected; pass --vault-root with an existing absolute Notepad vault path".to_string(),
        ))
    }

    fn forget(&self, _cancel: &CancelToken) -> Result<VaultNoteReceipt> {
        Err(CoreError::ToolUnavailable(
            "Vault memory writes are not connected; pass --vault-root with an existing absolute Notepad vault path".to_string(),
        ))
    }

    fn topic(
        &self,
        topic: &str,
        limit: usize,
        cancel: &CancelToken,
    ) -> Result<Vec<VaultNote>> {
        Ok(self
            .search(topic, limit, cancel)?
            .into_iter()
            .map(|hit| VaultNote {
                title: hit.title,
                rel_path: hit.rel_path,
                excerpt: String::new(),
            })
            .collect())
    }

    fn today(&self, _cancel: &CancelToken) -> Result<Vec<VaultNote>> {
        Err(CoreError::ToolUnavailable(
            "Vault #today reading is not connected; pass --vault-root with an existing absolute Notepad vault path".to_string(),
        ))
    }

    fn is_synthetic(&self) -> bool {
        false
    }
}

pub trait DailyPort: Send + Sync {
    fn today(&self, cancel: &CancelToken) -> Result<DailyBrief>;

    fn is_synthetic(&self) -> bool {
        false
    }
}

pub trait EchoPort: Send + Sync {
    fn run_task(&self, task: &str, cancel: &CancelToken) -> Result<EchoReceipt>;

    fn start(&self, cancel: &CancelToken) -> Result<LaunchReceipt>;

    fn can_start(&self) -> bool {
        false
    }

    fn is_synthetic(&self) -> bool {
        false
    }
}

#[derive(Debug, Default)]
pub struct UnavailableSearch;

impl SearchPort for UnavailableSearch {
    fn search(&self, _query: &str, _limit: usize, _cancel: &CancelToken) -> Result<Vec<SearchResult>> {
        Err(CoreError::ToolUnavailable(
            "Search is not connected; the typed Search feature-branch API is not merged".to_string(),
        ))
    }
}

#[derive(Debug, Default)]
pub struct UnavailableMonitor;

impl MonitorPort for UnavailableMonitor {
    fn latest(&self, _metric: MonitorMetric, _cancel: &CancelToken) -> Result<MonitorSample> {
        Err(CoreError::ToolUnavailable(
            "Monitor is not connected; no approved latest-sample adapter is available".to_string(),
        ))
    }
}

#[derive(Debug, Default)]
pub struct UnavailableLauncher;

impl LauncherPort for UnavailableLauncher {
    fn open(&self, _path: &Path, _cancel: &CancelToken) -> Result<LaunchReceipt> {
        Err(CoreError::ToolUnavailable(
            "No native launcher adapter is connected".to_string(),
        ))
    }
}

#[derive(Debug, Default)]
pub struct UnavailableVault;

impl VaultPort for UnavailableVault {
    fn search(
        &self,
        _query: &str,
        _limit: usize,
        _cancel: &CancelToken,
    ) -> Result<Vec<VaultSearchHit>> {
        Err(CoreError::ToolUnavailable(
            "No local vault is connected; pass --vault-root with an existing absolute Notepad vault path".to_string(),
        ))
    }
}

#[derive(Debug, Default)]
pub struct UnavailableDaily;

impl DailyPort for UnavailableDaily {
    fn today(&self, _cancel: &CancelToken) -> Result<DailyBrief> {
        Err(CoreError::ToolUnavailable(
            "Daily is not connected; no approved Calendar/Clock adapter is available".to_string(),
        ))
    }
}

#[derive(Debug, Default)]
pub struct UnavailableEcho;

impl EchoPort for UnavailableEcho {
    fn run_task(&self, _task: &str, _cancel: &CancelToken) -> Result<EchoReceipt> {
        Err(CoreError::EchoNotRunning(
            "Echo is not running; no per-user control endpoint is configured".to_string(),
        ))
    }

    fn start(&self, _cancel: &CancelToken) -> Result<LaunchReceipt> {
        Err(CoreError::ToolUnavailable(
            "Echo start is not configured; start Echo per-user yourself".to_string(),
        ))
    }
}

pub mod mock {
    use super::*;

    #[derive(Clone, Debug)]
    pub struct MockSearchPort {
        results: Vec<SearchResult>,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl MockSearchPort {
        pub fn new(results: Vec<SearchResult>) -> Self {
            Self {
                results,
                calls: Arc::new(Mutex::new(Vec::new())),
            }
        }

        pub fn calls(&self) -> Arc<Mutex<Vec<String>>> {
            Arc::clone(&self.calls)
        }
    }

    impl SearchPort for MockSearchPort {
        fn search(&self, query: &str, limit: usize, cancel: &CancelToken) -> Result<Vec<SearchResult>> {
            cancel.check()?;
            self.calls
                .lock()
                .map_err(|_| CoreError::Internal("Mock Search lock failed".to_string()))?
                .push(query.to_string());
            let needle = query.to_lowercase();
            let results = self
                .results
                .iter()
                .filter(|result| {
                    format!("{} {} {}", result.id, result.title, result.subtitle)
                        .to_lowercase()
                        .contains(&needle)
                })
                .take(limit)
                .cloned()
                .map(|mut result| {
                    result.synthetic = true;
                    result
                })
                .collect();
            cancel.check()?;
            Ok(results)
        }

        fn is_synthetic(&self) -> bool {
            true
        }
    }

    #[derive(Clone, Debug, Default)]
    pub struct MockMonitorPort;

    impl MonitorPort for MockMonitorPort {
        fn latest(&self, metric: MonitorMetric, cancel: &CancelToken) -> Result<MonitorSample> {
            cancel.check()?;
            let captured_unix_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let (value, unit) = match metric {
                MonitorMetric::Cpu => (12.5, "percent"),
                MonitorMetric::Memory => (42.0, "percent"),
                MonitorMetric::Gpu => (7.0, "percent"),
            };
            Ok(MonitorSample {
                metric,
                value,
                unit: unit.to_string(),
                captured_unix_ms,
                synthetic: true,
            })
        }

        fn is_synthetic(&self) -> bool {
            true
        }
    }

    #[derive(Clone, Debug, Default)]
    pub struct MockDailyPort;

    impl DailyPort for MockDailyPort {
        fn today(&self, cancel: &CancelToken) -> Result<DailyBrief> {
            cancel.check()?;
            Ok(DailyBrief {
                entries: Vec::new(),
                synthetic: true,
            })
        }

        fn is_synthetic(&self) -> bool {
            true
        }
    }

    #[derive(Clone, Debug, Default)]
    pub struct RecordingLauncher {
        calls: Arc<Mutex<Vec<PathBuf>>>,
    }

    impl RecordingLauncher {
        pub fn calls(&self) -> Arc<Mutex<Vec<PathBuf>>> {
            Arc::clone(&self.calls)
        }
    }

    impl LauncherPort for RecordingLauncher {
        fn open(&self, path: &Path, cancel: &CancelToken) -> Result<LaunchReceipt> {
            cancel.check()?;
            self.calls
                .lock()
                .map_err(|_| CoreError::Internal("Mock launcher lock failed".to_string()))?
                .push(path.to_path_buf());
            Ok(LaunchReceipt {
                detail: format!("Synthetic launch recorded for {}", display_path(path)),
                synthetic: true,
            })
        }

        fn is_synthetic(&self) -> bool {
            true
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeLauncher;

#[cfg(windows)]
impl LauncherPort for NativeLauncher {
    fn open(&self, path: &Path, cancel: &CancelToken) -> Result<LaunchReceipt> {
        use std::{os::windows::ffi::OsStrExt, ptr::null};

        cancel.check()?;
        let wide = |value: &std::ffi::OsStr| -> Result<Vec<u16>> {
            let mut units = value.encode_wide().collect::<Vec<_>>();
            if units.contains(&0) {
                return Err(CoreError::InvalidArguments(
                    "Launcher paths cannot contain interior NULs".to_string(),
                ));
            }
            units.push(0);
            Ok(units)
        };
        let path_wide = wide(path.as_os_str())?;
        let operation = wide(std::ffi::OsStr::new("open"))?;
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                operation: *const u16,
                file: *const u16,
                parameters: *const u16,
                directory: *const u16,
                show: i32,
            ) -> *mut std::ffi::c_void;
        }
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                path_wide.as_ptr(),
                null(),
                null(),
                1,
            ) as isize
        };
        if result <= 32 {
            return Err(CoreError::ToolFailed(format!(
                "ShellExecuteW rejected the request with result {result}"
            )));
        }
        Ok(LaunchReceipt {
            detail: format!("ShellExecuteW returned receipt {result}; window state is unknown"),
            synthetic: false,
        })
    }
}
