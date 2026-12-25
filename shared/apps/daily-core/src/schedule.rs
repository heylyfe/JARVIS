//! Reminders the system shows while an app is closed.
//!
//! The open app always wins: it notifies at the deadline and removes the
//! scheduled copy, which is set a few seconds later. If the app is closed the
//! copy appears, and [`HandedOff`] tells the next launch not to repeat it.

use crate::clock::ClockNow;
use crate::storage::atomic_write;
use notifications_core::{DeliveryBackend, Notification, Notifier, Scheduled};
use std::collections::BTreeMap;
use std::path::Path;

pub const SCHEDULE_HORIZON_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// How long the open app gets to notify first.
pub const GRACE_MS: u64 = 3_000;
const MAX_SCHEDULED: usize = 64;

/// What was handed to the system, by dedup key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HandedOff(BTreeMap<String, u64>);

impl HandedOff {
    /// A missing or damaged file means nothing was handed off, so the app
    /// notifies by itself.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(Self)
            .unwrap_or_default()
    }

    pub fn shown_by_system(
        &self,
        notification: &Notification,
        deadline_ms: u64,
        now: ClockNow,
    ) -> bool {
        self.0.get(notification.effective_dedup_key()) == Some(&deadline_ms)
            && now.unix_ms > deadline_ms + GRACE_MS
    }

    /// Makes the system schedule match `items` (unshifted deadlines).
    pub fn sync<B: DeliveryBackend>(
        &mut self,
        path: &Path,
        group: &str,
        items: Vec<Scheduled>,
        notifier: &mut Notifier<B>,
    ) -> Result<(), String> {
        let wanted = Self(
            items
                .iter()
                .map(|item| {
                    (
                        item.notification.effective_dedup_key().to_owned(),
                        item.at_unix_ms,
                    )
                })
                .collect(),
        );
        if wanted == *self {
            return Ok(());
        }
        let shifted = items
            .into_iter()
            .map(|item| Scheduled {
                at_unix_ms: item.at_unix_ms + GRACE_MS,
                ..item
            })
            .collect::<Vec<_>>();
        notifier
            .replace_schedule(group, &shifted)
            .map_err(|error| error.to_string())?;
        let json = serde_json::to_vec(&wanted.0).map_err(|error| error.to_string())?;
        atomic_write(path, &json).map_err(|error| error.to_string())?;
        *self = wanted;
        Ok(())
    }
}

pub(crate) fn soonest(mut items: Vec<Scheduled>) -> Vec<Scheduled> {
    items.sort_by_key(|item| item.at_unix_ms);
    items.truncate(MAX_SCHEDULED);
    items
}
