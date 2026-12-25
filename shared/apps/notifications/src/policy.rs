use crate::model::{Notification, Severity};
use resource_engine::PolicyState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};

/// The current time, as the caller sees it. Local minute of day comes from
/// the caller so this crate needs no time-zone database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    pub unix_secs: u64,
    /// 0..=1439, local wall clock.
    pub local_minute: u16,
}

/// Quiet hours in local minutes since midnight. `start > end` wraps midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuietHours {
    pub start_minute: u16,
    pub end_minute: u16,
}

impl QuietHours {
    pub fn contains(self, minute: u16) -> bool {
        if self.start_minute == self.end_minute {
            false
        } else if self.start_minute < self.end_minute {
            (self.start_minute..self.end_minute).contains(&minute)
        } else {
            minute >= self.start_minute || minute < self.end_minute
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourcePolicy {
    pub enabled: bool,
    pub min_severity: Severity,
}

impl Default for SourcePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            min_severity: Severity::Info,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationConfig {
    pub enabled: bool,
    pub quiet_hours: Option<QuietHours>,
    pub silence_while_gaming: bool,
    /// Critical notifications still pop up during quiet hours and gaming.
    pub critical_breaks_through: bool,
    /// Per source, per rolling minute. Critical is never rate limited.
    pub rate_limit_per_minute: u32,
    pub dedup_window_secs: u64,
    pub history_max_entries: usize,
    pub history_max_age_secs: u64,
    pub sources: BTreeMap<String, SourcePolicy>,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            quiet_hours: Some(QuietHours {
                start_minute: 23 * 60,
                end_minute: 7 * 60,
            }),
            silence_while_gaming: true,
            critical_breaks_through: true,
            rate_limit_per_minute: 5,
            dedup_window_secs: 10 * 60,
            history_max_entries: 500,
            history_max_age_secs: 7 * 24 * 60 * 60,
            sources: BTreeMap::new(),
        }
    }
}

impl NotificationConfig {
    pub fn source(&self, name: &str) -> SourcePolicy {
        self.sources.get(name).copied().unwrap_or_default()
    }
}

/// Windows' own view, from `SHQueryUserNotificationState`. Windows Do Not
/// Disturb is not readable through a supported API; Windows applies it to
/// our toasts by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SystemPresence {
    #[default]
    Available,
    /// Full-screen app, exclusive D3D or presentation mode.
    Busy,
    /// Locked, screen saver or another user's session.
    Away,
    /// First hour after a new account's first sign-in or an OS upgrade.
    WindowsQuietTime,
}

/// Reads Resource Engine's current policy state (Gaming, Standby, ...).
pub trait ActivitySource {
    fn policy_state(&self) -> PolicyState;
}

/// Reads Windows' notification state.
pub trait SystemPresenceSource {
    fn system_presence(&self) -> SystemPresence;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SilentReason {
    QuietHours,
    Gaming,
    FullScreen,
    Away,
    WindowsQuietTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DropReason {
    AllDisabled,
    SourceDisabled,
    BelowMinSeverity,
    Expired,
    Duplicate,
    RateLimited,
}

/// What the policy decided before delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Pop up and keep in the Windows notification center.
    Popup,
    /// Straight to the notification center, no popup or sound.
    Silent(SilentReason),
    /// Not sent to Windows; kept only in LyfeOS history.
    Drop(DropReason),
}

/// Remembers recent notifications for de-duplication and rate limiting.
#[derive(Debug, Default)]
pub(crate) struct Memory {
    last_seen: HashMap<(String, String), u64>,
    recent: HashMap<String, VecDeque<u64>>,
}

impl Memory {
    /// Forgets a notification that never reached Windows, so a retry is
    /// not dropped as its own duplicate.
    pub(crate) fn forget(&mut self, notification: &Notification) {
        self.last_seen.remove(&(
            notification.source.as_str().to_owned(),
            notification.effective_dedup_key().to_owned(),
        ));
    }

    pub(crate) fn decide(
        &mut self,
        config: &NotificationConfig,
        notification: &Notification,
        activity: PolicyState,
        presence: SystemPresence,
        now: Now,
    ) -> Decision {
        if notification
            .expires_at
            .is_some_and(|at| at <= now.unix_secs)
        {
            return Decision::Drop(DropReason::Expired);
        }
        if !config.enabled {
            return Decision::Drop(DropReason::AllDisabled);
        }
        let source = config.source(notification.source.as_str());
        if !source.enabled {
            return Decision::Drop(DropReason::SourceDisabled);
        }
        if notification.severity < source.min_severity {
            return Decision::Drop(DropReason::BelowMinSeverity);
        }

        let key = (
            notification.source.as_str().to_owned(),
            notification.effective_dedup_key().to_owned(),
        );
        if let Some(&seen) = self.last_seen.get(&key) {
            if now.unix_secs.saturating_sub(seen) < config.dedup_window_secs {
                return Decision::Drop(DropReason::Duplicate);
            }
        }
        self.last_seen
            .retain(|_, seen| now.unix_secs.saturating_sub(*seen) < config.dedup_window_secs);

        let critical = notification.severity == Severity::Critical;
        if !critical {
            let recent = self
                .recent
                .entry(notification.source.as_str().to_owned())
                .or_default();
            while recent
                .front()
                .is_some_and(|&t| now.unix_secs.saturating_sub(t) >= 60)
            {
                recent.pop_front();
            }
            if recent.len() >= config.rate_limit_per_minute as usize {
                return Decision::Drop(DropReason::RateLimited);
            }
            recent.push_back(now.unix_secs);
        }
        // Only now: a rate-limited message must not block its own resend.
        self.last_seen.insert(key, now.unix_secs);

        let breaks_through = critical && config.critical_breaks_through;
        let silent = match presence {
            SystemPresence::Away => Some(SilentReason::Away),
            SystemPresence::WindowsQuietTime => Some(SilentReason::WindowsQuietTime),
            SystemPresence::Busy if config.silence_while_gaming => Some(SilentReason::FullScreen),
            _ if activity == PolicyState::Standby => Some(SilentReason::Away),
            _ if activity == PolicyState::Gaming && config.silence_while_gaming => {
                Some(SilentReason::Gaming)
            }
            _ if config
                .quiet_hours
                .is_some_and(|q| q.contains(now.local_minute)) =>
            {
                Some(SilentReason::QuietHours)
            }
            _ => None,
        };
        match silent {
            // Away and Windows quiet time always win: nobody is there to see
            // a popup, or Windows asked apps to hold back.
            Some(reason @ (SilentReason::Away | SilentReason::WindowsQuietTime)) => {
                Decision::Silent(reason)
            }
            Some(_) if breaks_through => Decision::Popup,
            Some(reason) => Decision::Silent(reason),
            None => Decision::Popup,
        }
    }
}
