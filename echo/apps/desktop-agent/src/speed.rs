use crate::uia::{parse_named_click, ElementExpectation, ScreenFingerprint};
use freefall_lines::{parse_line, Parsed};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const STORE_VERSION: u32 = 1;
const MAX_MACROS: usize = 32;
pub const MAX_MACRO_STEPS: usize = 5;
const MAX_MACRO_BYTES: u64 = 1024 * 1024;
const MAX_HISTORY_BYTES: u64 = 256 * 1024;
pub const HISTORY_LIMIT: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroStep {
    pub line: String,
    pub target: Option<ElementExpectation>,
    pub screen: ScreenFingerprint,
    pub require_confirm: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Macro {
    pub name: String,
    pub task: String,
    pub steps: Vec<MacroStep>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MacroFile {
    version: u32,
    macros: Vec<Macro>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryEntry {
    pub task_id: u64,
    pub title: String,
    pub result: String,
    pub mode: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryFile {
    version: u32,
    entries: Vec<HistoryEntry>,
}

#[derive(Clone, Debug)]
pub(crate) struct RecordedStep {
    pub line: String,
    pub target: Option<ElementExpectation>,
    pub screen: ScreenFingerprint,
    pub verdict: String,
    pub require_confirm: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct FinishedTask {
    pub id: u64,
    pub title: String,
    pub state: String,
    pub outcome: String,
    pub mode: String,
    pub records: Vec<RecordedStep>,
    pub macroable: bool,
}

#[derive(Clone, Debug)]
pub struct LocalState {
    root: Arc<PathBuf>,
    finished: Arc<Mutex<BTreeMap<u64, FinishedTask>>>,
    apps: fn() -> Vec<String>,
}

impl Default for LocalState {
    fn default() -> Self {
        Self::with_root(default_root().unwrap_or_default()).with_apps(crate::apps::installed)
    }
}

impl LocalState {
    pub fn with_root(root: PathBuf) -> Self {
        Self {
            root: Arc::new(root),
            finished: Arc::new(Mutex::new(BTreeMap::new())),
            apps: Vec::new,
        }
    }

    /// Where the names of the installed apps come from.
    pub fn with_apps(mut self, apps: fn() -> Vec<String>) -> Self {
        self.apps = apps;
        self
    }

    pub(crate) fn installed_apps(&self) -> Vec<String> {
        (self.apps)()
    }

    pub fn root(&self) -> &Path {
        self.root.as_path()
    }

    fn existing_root(&self) -> Result<&Path, String> {
        let root = self.root();
        if root.as_os_str().is_empty() {
            Err("could not find your user folder".into())
        } else {
            Ok(root)
        }
    }

    pub fn history(&self) -> Result<Vec<HistoryEntry>, String> {
        let _completed = self
            .finished
            .lock()
            .map_err(|_| "Echo history lock failed".to_string())?;
        read_history(&self.existing_root()?.join("history.json"))
    }

    pub fn forget_history(&self) -> Result<(), String> {
        let mut completed = self
            .finished
            .lock()
            .map_err(|_| "Echo history lock failed".to_string())?;
        let path = self.existing_root()?.join("history.json");
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("could not forget Echo history: {error}")),
        }
        completed.clear();
        Ok(())
    }

    pub fn save_macro(&self, id: u64, name: &str) -> Result<Macro, String> {
        validate_macro_name(name)?;
        let completed = self
            .finished
            .lock()
            .map_err(|_| "Echo history lock failed".to_string())?;
        let finished = completed
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("unknown finished task {id}; only the last 20 are retained"))?;
        if finished.state != "done" || finished.outcome != "completed" {
            return Err("only a successfully finished task can be saved as a macro".into());
        }
        let mut macro_value = Macro::from_finished(&finished)?;
        macro_value.name = name.to_string();
        save_macro(&self.existing_root()?.join("macros.json"), macro_value)
    }

    pub fn macro_named(&self, name: &str) -> Result<Macro, String> {
        validate_macro_name(name)?;
        let _completed = self
            .finished
            .lock()
            .map_err(|_| "Echo history lock failed".to_string())?;
        let key = macro_key(name);
        read_macros(&self.existing_root()?.join("macros.json"))?
            .into_iter()
            .find(|macro_value| macro_key(&macro_value.name) == key)
            .ok_or_else(|| format!("no saved macro named {name:?}"))
    }

    pub(crate) fn record_finished(&self, finished: FinishedTask) -> Result<(), String> {
        let root = self.existing_root()?;
        let entry = HistoryEntry {
            task_id: finished.id,
            title: finished.title.clone(),
            result: finished.outcome.clone(),
            mode: finished.mode.clone(),
        };
        let mut completed = self
            .finished
            .lock()
            .map_err(|_| "Echo history lock failed".to_string())?;
        completed.insert(finished.id, finished);
        while completed.len() > HISTORY_LIMIT {
            completed.pop_first();
        }
        let path = root.join("history.json");
        let mut entries = read_history(&path)?;
        entries.push(entry);
        if entries.len() > HISTORY_LIMIT {
            let drop = entries.len() - HISTORY_LIMIT;
            entries.drain(0..drop);
        }
        write_json(
            &path,
            &HistoryFile {
                version: STORE_VERSION,
                entries,
            },
        )
    }
}

/// Echo history and saved macros. The default is the `echo` folder inside
/// Jarvis's settings folder; `DESKTOP_AGENT_STATE_DIR` overrides it.
pub fn default_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("DESKTOP_AGENT_STATE_DIR") {
        return Some(PathBuf::from(dir));
    }
    if let Ok(paths) = jarvis_settings::settings::Paths::default_paths() {
        if let Some(dir) = paths.config_file.parent() {
            return Some(dir.join("echo"));
        }
    }
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|home| PathBuf::from(home).join(".freefall"))
}

pub fn validate_macro_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > 64
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-' | '_'))
        || !name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric())
        || !name
            .chars()
            .last()
            .is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        return Err(
            "macro name must be 1 to 64 characters using letters, numbers, spaces, '-' or '_'"
                .into(),
        );
    }
    Ok(())
}

pub fn macro_key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn macro_request(text: &str) -> Option<&str> {
    let text = text.trim();
    if let Some(name) = text.strip_prefix("macro:") {
        return Some(name);
    }
    if text.eq_ignore_ascii_case("run macro") {
        return Some("");
    }
    text.get(..10)
        .filter(|prefix| prefix.eq_ignore_ascii_case("run macro "))
        .map(|_| &text[10..])
}

impl Macro {
    fn from_finished(finished: &FinishedTask) -> Result<Self, String> {
        if !finished.macroable {
            return Err("this task has planner output that cannot be recorded safely".into());
        }
        if finished.records.is_empty() || finished.records.len() > MAX_MACRO_STEPS {
            return Err(format!(
                "a macro needs 1 to {MAX_MACRO_STEPS} recorded actions"
            ));
        }
        let mut steps = Vec::new();
        for record in &finished.records {
            if !record.screen.is_complete() {
                return Err("macro recording needs a complete screen frame for every step".into());
            }
            if record.line.is_empty() || record.line.chars().count() > 256 {
                return Err("macro steps must contain 1 to 256 characters".into());
            }
            if !matches!(record.verdict.as_str(), "allow" | "confirm") {
                return Err(format!("macro step was not approved: {}", record.line));
            }
            let named = parse_named_click(&record.line)?.is_some();
            if named {
                if record.target.is_none() {
                    return Err("named macro steps must resolve through UI Automation".into());
                }
            } else {
                if record.target.is_some() {
                    return Err(
                        "direct element numbers cannot be saved; use a named UIA target".into(),
                    );
                }
                let verb = record.line.split_whitespace().next().unwrap_or("");
                if matches!(verb, "click" | "double" | "move" | "drag" | "scroll") {
                    return Err("numeric coordinates cannot be saved in a macro".into());
                }
                if !matches!(verb, "press" | "type" | "open") {
                    return Err(format!("unsupported macro step: {}", record.line));
                }
                if !matches!(
                    parse_line(&record.line, None, None, 0, None, true),
                    Some(Parsed::Command(_))
                ) {
                    return Err(format!("invalid macro step: {}", record.line));
                }
            }
            steps.push(MacroStep {
                line: record.line.clone(),
                target: record.target.clone(),
                screen: record.screen.clone(),
                require_confirm: record.require_confirm || record.verdict == "confirm",
            });
        }
        Ok(Self {
            name: String::new(),
            task: finished.title.clone(),
            steps,
        })
    }
}

fn save_macro(path: &Path, macro_value: Macro) -> Result<Macro, String> {
    if macro_value.name.is_empty() {
        return Err("macro name cannot be empty".into());
    }
    let mut macros = read_macros(path)?;
    let key = macro_key(&macro_value.name);
    if let Some(existing) = macros
        .iter_mut()
        .find(|existing| macro_key(&existing.name) == key)
    {
        *existing = macro_value.clone();
    } else {
        if macros.len() >= MAX_MACROS {
            return Err(format!("at most {MAX_MACROS} macros can be saved"));
        }
        macros.push(macro_value.clone());
    }
    write_json(
        path,
        &MacroFile {
            version: STORE_VERSION,
            macros,
        },
    )?;
    Ok(macro_value)
}

fn read_macros(path: &Path) -> Result<Vec<Macro>, String> {
    let Some(file) = read_json::<MacroFile>(path, MAX_MACRO_BYTES)? else {
        return Ok(Vec::new());
    };
    if file.version != STORE_VERSION {
        return Err(format!("unsupported macro file version {}", file.version));
    }
    if file.macros.len() > MAX_MACROS {
        return Err(format!("macro file has more than {MAX_MACROS} entries"));
    }
    let mut names = std::collections::HashSet::new();
    for macro_value in &file.macros {
        validate_macro_name(&macro_value.name)?;
        if !names.insert(macro_key(&macro_value.name)) {
            return Err(format!("duplicate macro name {:?}", macro_value.name));
        }
        validate_macro(macro_value)?;
    }
    Ok(file.macros)
}

fn validate_macro(macro_value: &Macro) -> Result<(), String> {
    if macro_value.task.is_empty() || macro_value.task.chars().count() > 256 {
        return Err(format!(
            "macro {:?} has an invalid task title",
            macro_value.name
        ));
    }
    if macro_value.steps.is_empty() || macro_value.steps.len() > MAX_MACRO_STEPS {
        return Err(format!(
            "macro {:?} needs 1 to {MAX_MACRO_STEPS} steps",
            macro_value.name
        ));
    }
    for step in &macro_value.steps {
        if step.line.is_empty() || step.line.chars().count() > 256 || !step.screen.is_complete() {
            return Err(format!("macro {:?} has an invalid step", macro_value.name));
        }
        let named = parse_named_click(&step.line)?.is_some();
        if named != step.target.is_some() {
            return Err(format!(
                "macro {:?} has a step without matching UIA metadata",
                macro_value.name
            ));
        }
        if !named {
            let verb = step.line.split_whitespace().next().unwrap_or("");
            if !matches!(verb, "press" | "type" | "open")
                || !matches!(
                    parse_line(&step.line, None, None, 0, None, true),
                    Some(Parsed::Command(_))
                )
            {
                return Err(format!("macro {:?} has an invalid step", macro_value.name));
            }
        }
    }
    Ok(())
}

fn read_history(path: &Path) -> Result<Vec<HistoryEntry>, String> {
    let Some(file) = read_json::<HistoryFile>(path, MAX_HISTORY_BYTES)? else {
        return Ok(Vec::new());
    };
    if file.version != STORE_VERSION {
        return Err(format!("unsupported history file version {}", file.version));
    }
    let start = file.entries.len().saturating_sub(HISTORY_LIMIT);
    Ok(file.entries[start..].to_vec())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path, limit: u64) -> Result<Option<T>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} is too large", path.display()));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| format!("{}: invalid JSON: {error}", path.display()))
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent folder", path.display()))?;
    std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!(
        "{}.{}.tmp",
        path.extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("json"),
        std::process::id()
    ));
    std::fs::write(&temporary, bytes)
        .map_err(|error| format!("{}: {error}", temporary.display()))?;
    #[cfg(windows)]
    {
        let backup = path.with_extension(format!(
            "{}.{}.backup",
            path.extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("json"),
            std::process::id()
        ));
        if path.exists() {
            let _ = std::fs::remove_file(&backup);
            if let Err(error) = std::fs::rename(path, &backup) {
                let _ = std::fs::remove_file(&temporary);
                return Err(format!("{}: {error}", path.display()));
            }
        }
        return match std::fs::rename(&temporary, path) {
            Ok(()) => {
                let _ = std::fs::remove_file(backup);
                Ok(())
            }
            Err(error) => {
                if backup.exists() {
                    let _ = std::fs::rename(backup, path);
                }
                let _ = std::fs::remove_file(temporary);
                Err(format!("{}: {error}", path.display()))
            }
        };
    }
    #[cfg(not(windows))]
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        format!("{}: {error}", path.display())
    })
}

pub fn history_value(entries: &[HistoryEntry]) -> Value {
    serde_json::to_value(entries).unwrap_or_else(|_| Value::Array(Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlanContext;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn default_state_root_is_the_jarvis_echo_folder() {
        if std::env::var_os("DESKTOP_AGENT_STATE_DIR").is_some() {
            return;
        }
        let expected = jarvis_settings::settings::Paths::default_paths()
            .unwrap()
            .config_file
            .parent()
            .unwrap()
            .join("echo");
        assert_eq!(default_root().unwrap(), expected);
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "desktop-agent-speed-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn screen() -> ScreenFingerprint {
        ScreenFingerprint::capture(&PlanContext {
            frame_seq: Some(1),
            frame_width: Some(1280),
            frame_height: Some(800),
            frame_jpeg: Some(vec![1, 2, 3]),
            ..PlanContext::default()
        })
    }

    fn finished(id: u64, records: Vec<RecordedStep>) -> FinishedTask {
        FinishedTask {
            id,
            title: format!("task {id}"),
            state: "done".into(),
            outcome: "completed".into(),
            mode: "background".into(),
            records,
            macroable: true,
        }
    }

    fn record(line: &str, verdict: &str) -> RecordedStep {
        RecordedStep {
            line: line.into(),
            target: None,
            screen: screen(),
            verdict: verdict.into(),
            require_confirm: false,
        }
    }

    #[test]
    fn history_keeps_only_the_last_twenty_and_forget_removes_the_file() {
        let dir = TempDir::new();
        let state = LocalState::with_root(dir.0.clone());
        for id in 1..=25 {
            state.record_finished(finished(id, Vec::new())).unwrap();
        }
        let entries = state.history().unwrap();
        assert_eq!(entries.len(), 20);
        assert_eq!(entries.first().unwrap().task_id, 6);
        assert_eq!(entries.last().unwrap().task_id, 25);
        assert!(dir.0.join("history.json").exists());
        state.forget_history().unwrap();
        assert!(state.history().unwrap().is_empty());
        assert!(!dir.0.join("history.json").exists());
    }

    #[test]
    fn macro_round_trip_preserves_confirmation_and_rejects_coordinates() {
        let dir = TempDir::new();
        let state = LocalState::with_root(dir.0.clone());
        state
            .record_finished(finished(1, vec![record("press alt+f4", "confirm")]))
            .unwrap();
        let saved = state.save_macro(1, "Close carefully").unwrap();
        assert!(saved.steps[0].require_confirm);
        assert_eq!(state.macro_named("close carefully").unwrap(), saved);
        let plain = std::fs::read_to_string(dir.0.join("macros.json")).unwrap();
        assert!(plain.contains("Close carefully"));

        state
            .record_finished(finished(2, vec![record("click 10 20", "allow")]))
            .unwrap();
        assert!(state
            .save_macro(2, "Bad coordinates")
            .unwrap_err()
            .contains("coordinates"));
    }
}
