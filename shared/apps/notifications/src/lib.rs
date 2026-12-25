//! Shared notification core for LyfeOS apps.
//!
//! Apps build a [`Notification`] and hand it to a [`Notifier`]. The notifier
//! validates it, applies settings, de-duplication, rate limits, quiet hours
//! and gaming/full-screen suppression, delivers it through a
//! [`DeliveryBackend`] (Windows toast, or [`FakeBackend`] in tests) and keeps
//! a capped [`History`]. Notifications never approve anything: the only click
//! action opens the owning app's screen. See `docs/notifications/DESIGN.md`.

mod activity;
mod delivery;
mod history;
mod model;
mod policy;
pub mod settings;
#[cfg(windows)]
pub mod windows;

pub use activity::{ActivityPoll, ResourceEngineActivity};
pub use delivery::{
    activation_uri, parse_activation, toast_tag, toast_xml, Delivery, DeliveryBackend,
    DeliveryError, FakeBackend, NotifyOptions, Scheduled, Thumbnail, ACTIVATION_SCHEME,
};
pub use history::{History, HistoryEntry, Outcome};
pub use model::{
    Action, Activation, Notification, NotificationError, Severity, Source, MAX_ACTIONS,
    MAX_BODY_CHARS, MAX_TITLE_CHARS,
};
pub use policy::{
    ActivitySource, Decision, DropReason, NotificationConfig, Now, QuietHours, SilentReason,
    SourcePolicy, SystemPresence, SystemPresenceSource,
};
pub use resource_engine::PolicyState;

use policy::Memory;

/// Fixed activity, for tests and for apps that have no Resource Engine link.
#[derive(Clone, Copy, Debug)]
pub struct FixedActivity(pub PolicyState);

impl ActivitySource for FixedActivity {
    fn policy_state(&self) -> PolicyState {
        self.0
    }
}

/// Fixed Windows presence, for tests and non-Windows builds.
#[derive(Clone, Copy, Debug, Default)]
pub struct FixedPresence(pub SystemPresence);

impl SystemPresenceSource for FixedPresence {
    fn system_presence(&self) -> SystemPresence {
        self.0
    }
}

/// What happened to one `notify` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// History id. Duplicates return the id of the entry they were folded into.
    pub id: u64,
    pub outcome: Outcome,
}

pub struct Notifier<B: DeliveryBackend> {
    config: NotificationConfig,
    backend: B,
    activity: Box<dyn ActivitySource>,
    presence: Box<dyn SystemPresenceSource>,
    memory: Memory,
    history: History,
    next_id: u64,
}

impl<B: DeliveryBackend> Notifier<B> {
    pub fn new(
        config: NotificationConfig,
        backend: B,
        activity: Box<dyn ActivitySource>,
        presence: Box<dyn SystemPresenceSource>,
    ) -> Self {
        let history = History::new(config.history_max_entries, config.history_max_age_secs);
        Self {
            config,
            backend,
            activity,
            presence,
            memory: Memory::default(),
            history,
            next_id: 1,
        }
    }

    /// Restores a saved history; new ids continue after the highest one.
    pub fn with_history(mut self, history: History) -> Self {
        self.next_id = history.entries().map(|e| e.id + 1).max().unwrap_or(1);
        self.history = history;
        self
    }

    pub fn set_config(&mut self, config: NotificationConfig, now: Now) {
        self.history.set_limits(
            config.history_max_entries,
            config.history_max_age_secs,
            now.unix_secs,
        );
        self.config = config;
    }

    pub fn config(&self) -> &NotificationConfig {
        &self.config
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn notify(
        &mut self,
        notification: Notification,
        now: Now,
    ) -> Result<Receipt, NotificationError> {
        self.notify_with_options(notification, now, NotifyOptions::default())
    }

    pub fn notify_with_options(
        &mut self,
        notification: Notification,
        now: Now,
        options: NotifyOptions<'_>,
    ) -> Result<Receipt, NotificationError> {
        notification.validate()?;
        let decision = self.memory.decide(
            &self.config,
            &notification,
            self.activity.policy_state(),
            self.presence.system_presence(),
            now,
        );

        if decision == Decision::Drop(DropReason::Duplicate)
            && self.history.record_duplicate(&notification, now.unix_secs)
        {
            let id = self
                .history
                .entries()
                .rev()
                .find(|e| {
                    e.notification.source == notification.source
                        && e.notification.effective_dedup_key()
                            == notification.effective_dedup_key()
                })
                .map(|e| e.id)
                .unwrap_or_default();
            return Ok(Receipt {
                id,
                outcome: Outcome::Dropped(DropReason::Duplicate),
            });
        }

        let id = self.next_id;
        self.next_id += 1;
        let outcome = match decision {
            Decision::Drop(reason) => Outcome::Dropped(reason),
            Decision::Popup | Decision::Silent(_) => {
                let popup = decision == Decision::Popup;
                let delivery = Delivery {
                    id,
                    notification: &notification,
                    popup,
                    thumbnail: options.thumbnail,
                    silent: options.silent,
                };
                match (self.backend.show(&delivery), decision) {
                    (Err(error), _) => {
                        self.memory.forget(&notification);
                        Outcome::Failed(error.0)
                    }
                    (Ok(()), Decision::Silent(reason)) => Outcome::Silent(reason),
                    (Ok(()), _) => Outcome::Shown,
                }
            }
        };
        self.history.push(HistoryEntry {
            id,
            received_at: now.unix_secs,
            last_seen_at: now.unix_secs,
            count: 1,
            notification,
            outcome: outcome.clone(),
        });
        Ok(Receipt { id, outcome })
    }

    /// Replaces what the system will show for `group` while the app is closed.
    /// Quiet hours and gaming rules cannot run then; Windows Do Not Disturb does.
    pub fn replace_schedule(
        &mut self,
        group: &str,
        items: &[Scheduled],
    ) -> Result<(), DeliveryError> {
        for item in items {
            item.notification
                .validate()
                .map_err(|error| DeliveryError(error.to_string()))?;
        }
        self.backend.replace_schedule(group, items)
    }

    /// Removes a notification from the Windows notification center (for
    /// example once the issue it reported is fixed). History keeps it.
    pub fn withdraw(&mut self, id: u64) -> Result<(), DeliveryError> {
        let source = self
            .history
            .entries()
            .find(|e| e.id == id)
            .map(|e| e.notification.source.clone())
            .ok_or_else(|| DeliveryError(format!("unknown notification {id}")))?;
        self.backend.withdraw(id, &source)
    }
}
