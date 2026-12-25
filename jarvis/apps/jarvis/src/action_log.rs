use std::{
    collections::VecDeque,
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    error::{CoreError, Result},
    full_access::{now_unix_ms, utc_date},
};

const LOG_ENTRY_VERSION: u32 = 1;
const RECENT_ACTION_LIMIT: usize = 20;
const MAX_LOG_LINE_BYTES: usize = 16 * 1024;
const MAX_SUMMARY_CHARS: usize = 4096;
const MAX_APP_CHARS: usize = 64;

fn default_action_app() -> String {
    "JARVIS".to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionLogKind {
    Action,
    Undo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionLogOutcome {
    Completed,
    Failed,
    Denied,
    Pending,
    Unverified,
}

impl ActionLogOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Denied => "denied",
            Self::Pending => "pending",
            Self::Unverified => "completed without verification",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoRecord {
    RemoveCreatedFolder { path: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionLogEntry {
    version: u32,
    pub id: u64,
    pub timestamp_unix_ms: u64,
    pub date_utc: String,
    pub kind: ActionLogKind,
    #[serde(default = "default_action_app")]
    pub app: String,
    pub summary: String,
    pub outcome: ActionLogOutcome,
    pub undo_of: Option<u64>,
    pub undo: Option<UndoRecord>,
}

impl ActionLogEntry {
    pub fn is_reversible(&self) -> bool {
        self.kind == ActionLogKind::Action
            && self.outcome == ActionLogOutcome::Completed
            && self.undo.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct ActionJournal {
    path: Option<PathBuf>,
    recent: VecDeque<ActionLogEntry>,
    last: Option<ActionLogEntry>,
    next_id: u64,
}

impl Default for ActionJournal {
    fn default() -> Self {
        Self {
            path: None,
            recent: VecDeque::new(),
            last: None,
            next_id: 1,
        }
    }
}

impl ActionJournal {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if !path.is_absolute() || path.as_os_str().is_empty() {
            return Err(CoreError::InvalidInput(
                "The Full Access action log requires an absolute file path".to_string(),
            ));
        }
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            if !parent.is_dir() {
                return Err(CoreError::InvalidInput(
                    "The Full Access action-log parent directory does not exist".to_string(),
                ));
            }
        }
        let mut journal = Self {
            path: Some(path.clone()),
            ..Self::default()
        };
        if path.exists() {
            let file = fs::File::open(&path).map_err(|error| {
                CoreError::InvalidInput(format!("Cannot open Full Access action log: {error}"))
            })?;
            for line in BufReader::new(file).lines() {
                let line = line.map_err(|error| {
                    CoreError::InvalidInput(format!("Cannot read Full Access action log: {error}"))
                })?;
                if line.len() > MAX_LOG_LINE_BYTES {
                    return Err(CoreError::InvalidInput(
                        "Full Access action-log line exceeds 16 KiB".to_string(),
                    ));
                }
                if line.trim().is_empty() {
                    continue;
                }
                let entry: ActionLogEntry = serde_json::from_str(&line).map_err(|error| {
                    CoreError::InvalidInput(format!("Invalid Full Access action-log JSON: {error}"))
                })?;
                validate_entry(&entry)?;
                journal.next_id = journal.next_id.max(entry.id.saturating_add(1));
                journal.push_recent(entry);
            }
        }
        Ok(journal)
    }

    pub fn is_persistent(&self) -> bool {
        self.path.is_some()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn recent(&self) -> Vec<&ActionLogEntry> {
        self.recent.iter().rev().collect()
    }

    pub fn last(&self) -> Option<&ActionLogEntry> {
        self.last.as_ref()
    }

    pub(crate) fn record(
        &mut self,
        summary: impl Into<String>,
        outcome: ActionLogOutcome,
        undo: Option<UndoRecord>,
    ) -> Result<ActionLogEntry> {
        self.record_with_app("JARVIS", summary, outcome, undo)
    }

    pub(crate) fn record_with_app(
        &mut self,
        app: impl Into<String>,
        summary: impl Into<String>,
        outcome: ActionLogOutcome,
        undo: Option<UndoRecord>,
    ) -> Result<ActionLogEntry> {
        let entry = self.new_entry(ActionLogKind::Action, app.into(), summary, outcome, None, undo)?;
        self.append(entry.clone())?;
        Ok(entry)
    }

    pub(crate) fn record_undo_with_app(
        &mut self,
        app: impl Into<String>,
        undo_of: u64,
        summary: impl Into<String>,
    ) -> Result<ActionLogEntry> {
        let entry = self.new_entry(
            ActionLogKind::Undo,
            app.into(),
            summary,
            ActionLogOutcome::Completed,
            Some(undo_of),
            None,
        )?;
        self.append(entry.clone())?;
        Ok(entry)
    }

    fn new_entry(
        &self,
        kind: ActionLogKind,
        app: String,
        summary: impl Into<String>,
        outcome: ActionLogOutcome,
        undo_of: Option<u64>,
        undo: Option<UndoRecord>,
    ) -> Result<ActionLogEntry> {
        if self.next_id == u64::MAX {
            return Err(CoreError::ResourceExceeded(
                "Full Access action-log ID sequence is exhausted".to_string(),
            ));
        }
        let app = sanitize_app(app);
        if app.is_empty() {
            return Err(CoreError::InvalidInput(
                "Full Access action-log apps cannot be empty".to_string(),
            ));
        }
        let summary = sanitize_summary(summary.into());
        if summary.is_empty() {
            return Err(CoreError::InvalidInput(
                "Full Access action-log summaries cannot be empty".to_string(),
            ));
        }
        let timestamp_unix_ms = now_unix_ms();
        Ok(ActionLogEntry {
            version: LOG_ENTRY_VERSION,
            id: self.next_id,
            timestamp_unix_ms,
            date_utc: utc_date(timestamp_unix_ms),
            kind,
            app,
            summary,
            outcome,
            undo_of,
            undo,
        })
    }

    fn append(&mut self, entry: ActionLogEntry) -> Result<()> {
        if let Some(path) = self.path.as_ref() {
            let mut bytes = serde_json::to_vec(&entry).map_err(|error| {
                CoreError::Internal(format!("Cannot encode Full Access action log: {error}"))
            })?;
            bytes.push(b'\n');
            if bytes.len() > MAX_LOG_LINE_BYTES {
                return Err(CoreError::ResourceExceeded(
                    "Full Access action-log entry exceeds 16 KiB".to_string(),
                ));
            }
            let mut options = OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path).map_err(|error| {
                CoreError::Internal(format!(
                    "Cannot open Full Access action log for append: {error}"
                ))
            })?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_data())
                .map_err(|error| {
                    CoreError::Internal(format!("Cannot append Full Access action log: {error}"))
                })?;
        }
        self.next_id = self.next_id.saturating_add(1);
        self.push_recent(entry);
        Ok(())
    }

    fn push_recent(&mut self, entry: ActionLogEntry) {
        self.recent.push_back(entry.clone());
        while self.recent.len() > RECENT_ACTION_LIMIT {
            self.recent.pop_front();
        }
        self.last = Some(entry);
    }
}

fn validate_entry(entry: &ActionLogEntry) -> Result<()> {
    if entry.version != LOG_ENTRY_VERSION
        || entry.id == 0
        || entry.app.trim().is_empty()
        || entry.app.chars().count() > MAX_APP_CHARS
        || entry.app.chars().any(char::is_control)
        || entry.summary.trim().is_empty()
        || entry.summary.chars().count() > MAX_SUMMARY_CHARS
        || (entry.kind == ActionLogKind::Undo) != entry.undo_of.is_some()
        || (entry.kind == ActionLogKind::Undo && entry.undo.is_some())
    {
        return Err(CoreError::InvalidInput(
            "Invalid Full Access action-log entry".to_string(),
        ));
    }
    Ok(())
}

fn sanitize_app(app: String) -> String {
    app.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(MAX_APP_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn sanitize_summary(summary: String) -> String {
    summary
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(MAX_SUMMARY_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_path(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "jarvis-action-log-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        directory.join("actions.jsonl")
    }

    #[test]
    fn full_log_is_append_only_and_recent_is_newest_twenty() {
        let path = test_path("bounded-recent");
        let mut journal = ActionJournal::open(&path).unwrap();
        for index in 0..25 {
            journal
                .record(format!("Action {index}"), ActionLogOutcome::Completed, None)
                .unwrap();
        }
        let recent = journal.recent();
        assert_eq!(recent.len(), 20);
        assert_eq!(recent[0].id, 25);
        assert_eq!(recent[19].id, 6);
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 25);

        let mut reopened = ActionJournal::open(&path).unwrap();
        assert_eq!(reopened.recent()[0].id, 25);
        let entry = reopened
            .record("Action 25", ActionLogOutcome::Completed, None)
            .unwrap();
        assert_eq!(entry.id, 26);
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 26);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn entries_without_an_app_remain_readable() {
        let path = test_path("legacy-app");
        fs::write(
            &path,
            "{\"version\":1,\"id\":1,\"timestamp_unix_ms\":0,\"date_utc\":\"1970-01-01\",\"kind\":\"action\",\"summary\":\"Old action\",\"outcome\":\"completed\",\"undo_of\":null,\"undo\":null}\n",
        )
        .unwrap();

        let journal = ActionJournal::open(&path).unwrap();

        assert_eq!(journal.recent()[0].app, "JARVIS");
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
