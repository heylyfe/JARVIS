use crate::model::Notification;
use crate::policy::{DropReason, SilentReason};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", content = "reason", rename_all = "snake_case")]
pub enum Outcome {
    Shown,
    Silent(SilentReason),
    Dropped(DropReason),
    /// The delivery backend failed; the message is kept here so it is not lost.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub received_at: u64,
    /// Last time a duplicate of this entry arrived.
    pub last_seen_at: u64,
    /// 1 + number of duplicates folded into this entry.
    pub count: u32,
    pub notification: Notification,
    pub outcome: Outcome,
}

/// Newest-last log of everything apps tried to say, capped by count and age.
#[derive(Clone, Debug, Default)]
pub struct History {
    entries: VecDeque<HistoryEntry>,
    max_entries: usize,
    max_age_secs: u64,
}

impl History {
    pub fn new(max_entries: usize, max_age_secs: u64) -> Self {
        Self {
            entries: VecDeque::new(),
            max_entries: max_entries.max(1),
            max_age_secs,
        }
    }

    pub fn set_limits(&mut self, max_entries: usize, max_age_secs: u64, now: u64) {
        self.max_entries = max_entries.max(1);
        self.max_age_secs = max_age_secs;
        self.prune(now);
    }

    pub fn push(&mut self, entry: HistoryEntry) {
        let now = entry.received_at;
        self.entries.push_back(entry);
        self.prune(now);
    }

    /// Folds a duplicate into the newest entry with the same source and key.
    pub fn record_duplicate(&mut self, notification: &Notification, now: u64) -> bool {
        let key = notification.effective_dedup_key();
        let found = self.entries.iter_mut().rev().find(|e| {
            e.notification.source == notification.source
                && e.notification.effective_dedup_key() == key
        });
        match found {
            Some(entry) => {
                entry.count = entry.count.saturating_add(1);
                entry.last_seen_at = now;
                true
            }
            None => false,
        }
    }

    pub fn prune(&mut self, now: u64) {
        while self.entries.len() > self.max_entries {
            self.entries.pop_front();
        }
        while self
            .entries
            .front()
            .is_some_and(|e| now.saturating_sub(e.last_seen_at) > self.max_age_secs)
        {
            self.entries.pop_front();
        }
    }

    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &HistoryEntry> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// One JSON object per line, oldest first.
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            out.push_str(&serde_json::to_string(entry).expect("history entry serializes"));
            out.push('\n');
        }
        out
    }

    /// Loads a JSONL log. Corrupt lines are skipped and counted, so one bad
    /// line never loses the rest of the history.
    pub fn from_jsonl(
        text: &str,
        max_entries: usize,
        max_age_secs: u64,
        now: u64,
    ) -> (Self, usize) {
        let mut history = Self::new(max_entries, max_age_secs);
        let mut skipped = 0;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            match serde_json::from_str::<HistoryEntry>(line) {
                Ok(entry) => history.entries.push_back(entry),
                Err(_) => skipped += 1,
            }
        }
        history.prune(now);
        (history, skipped)
    }
}
