use crate::calendar::{datetime_from_ms, resolve_local};
use crate::schedule::{self, HandedOff, SCHEDULE_HORIZON_MS};
use crate::storage::atomic_write;
use chrono::{Datelike, Duration};
use chrono_tz::Tz;
use notifications_core::{
    DeliveryBackend, Notification, NotificationError, Notifier, Outcome, Scheduled, Severity,
    Source,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

pub const STATE_VERSION: u8 = 1;
pub const MAX_LABEL_CHARS: usize = 128;
pub const MAX_DURATION_MS: u64 = 365 * 24 * 60 * 60 * 1000;
pub const FOCUS_TIMER_MS: u64 = 25 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockNow {
    pub unix_ms: u64,
    pub local_minute: u16,
}

impl ClockNow {
    pub fn notification_time(self) -> notifications_core::Now {
        notifications_core::Now {
            unix_secs: self.unix_ms / 1000,
            local_minute: self.local_minute,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    pub id: u64,
    pub label: String,
    pub duration_ms: u64,
    pub remaining_ms: u64,
    pub ends_at_ms: Option<u64>,
    pub status: TimerStatus,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TimerStatus {
    Running,
    Paused,
    Completed,
}

impl Timer {
    pub fn remaining(&self, now_ms: u64) -> u64 {
        match self.status {
            TimerStatus::Running => self.ends_at_ms.unwrap_or(now_ms).saturating_sub(now_ms),
            TimerStatus::Paused => self.remaining_ms,
            TimerStatus::Completed => 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AlarmRepeat {
    pub weekdays: BTreeSet<u8>,
    pub timezone: String,
    pub minute_of_day: u32,
}

impl AlarmRepeat {
    pub fn zone(&self) -> Result<Tz, ClockError> {
        self.timezone
            .parse()
            .map_err(|_| invalid(format!("unknown alarm time zone {}", self.timezone)))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Alarm {
    pub id: u64,
    pub label: String,
    pub at_unix_ms: u64,
    pub fired: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<AlarmRepeat>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Stopwatch {
    pub accumulated_ms: u64,
    pub started_at_ms: Option<u64>,
}

impl Stopwatch {
    pub fn elapsed(&self, now_ms: u64) -> u64 {
        self.accumulated_ms.saturating_add(
            self.started_at_ms
                .map(|started| now_ms.saturating_sub(started))
                .unwrap_or(0),
        )
    }

    pub fn running(&self) -> bool {
        self.started_at_ms.is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    format_version: u8,
    next_id: u64,
    timers: Vec<Timer>,
    alarms: Vec<Alarm>,
    stopwatch: Stopwatch,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            format_version: STATE_VERSION,
            next_id: 1,
            timers: Vec::new(),
            alarms: Vec::new(),
            stopwatch: Stopwatch::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fired {
    pub id: u64,
    pub label: String,
    pub kind: FiredKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FiredKind {
    Timer,
    Alarm,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    pub fired: Vec<Fired>,
    pub retry: Vec<String>,
}

#[derive(Debug)]
pub enum ClockError {
    Io(io::Error),
    Format(String),
    Invalid(String),
    Notification(NotificationError),
}

impl fmt::Display for ClockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "clock I/O error: {error}"),
            Self::Format(error) => write!(f, "clock state error: {error}"),
            Self::Invalid(error) => write!(f, "invalid clock operation: {error}"),
            Self::Notification(error) => write!(f, "notification error: {error}"),
        }
    }
}

impl std::error::Error for ClockError {}

impl From<io::Error> for ClockError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<NotificationError> for ClockError {
    fn from(error: NotificationError) -> Self {
        Self::Notification(error)
    }
}

fn invalid(message: impl Into<String>) -> ClockError {
    ClockError::Invalid(message.into())
}

fn label(value: &str) -> Result<String, ClockError> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > MAX_LABEL_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(invalid("label must contain 1-128 non-control characters"));
    }
    Ok(value.to_owned())
}

fn validate_repeat(repeat: &AlarmRepeat) -> Result<(), ClockError> {
    if repeat.weekdays.is_empty() || repeat.weekdays.iter().any(|day| *day > 6) {
        return Err(invalid(
            "repeating alarms need weekdays from Monday=0 to Sunday=6",
        ));
    }
    if repeat.minute_of_day >= 24 * 60 {
        return Err(invalid("alarm minute_of_day must be between 0 and 1439"));
    }
    repeat.zone()?;
    Ok(())
}

pub fn next_alarm_occurrence(repeat: &AlarmRepeat, after_unix_ms: u64) -> Result<u64, ClockError> {
    validate_repeat(repeat)?;
    let zone = repeat.zone()?;
    let after = datetime_from_ms(after_unix_ms).map_err(|error| invalid(error.to_string()))?;
    let first_date = after.with_timezone(&zone).date_naive();
    for offset in 0..=8 {
        let date = first_date
            .checked_add_signed(Duration::days(offset))
            .ok_or_else(|| invalid("alarm date is outside the supported range"))?;
        let weekday = date.weekday().num_days_from_monday() as u8;
        if !repeat.weekdays.contains(&weekday) {
            continue;
        }
        let naive = date
            .and_hms_opt(repeat.minute_of_day / 60, repeat.minute_of_day % 60, 0)
            .ok_or_else(|| invalid("invalid repeating alarm local time"))?;
        let Ok(candidate) = resolve_local(naive, zone) else {
            continue;
        };
        if u64::try_from(candidate.timestamp_millis()).is_ok_and(|value| value > after_unix_ms) {
            return u64::try_from(candidate.timestamp_millis())
                .map_err(|_| invalid("alarm deadline is outside the supported range"));
        }
    }
    Err(invalid(
        "could not find the next repeating alarm occurrence",
    ))
}

impl Clock {
    pub fn timers(&self) -> &[Timer] {
        &self.timers
    }

    pub fn alarms(&self) -> &[Alarm] {
        &self.alarms
    }

    pub fn stopwatch(&self) -> &Stopwatch {
        &self.stopwatch
    }

    pub fn start_timer(
        &mut self,
        name: &str,
        duration_ms: u64,
        now: ClockNow,
    ) -> Result<u64, ClockError> {
        if duration_ms == 0 || duration_ms > MAX_DURATION_MS {
            return Err(invalid("timer duration must be between 1 ms and 365 days"));
        }
        let name = label(name)?;
        let ends_at_ms = now
            .unix_ms
            .checked_add(duration_ms)
            .ok_or_else(|| invalid("timer deadline is outside the supported range"))?;
        let id = self.allocate_id()?;
        self.timers.push(Timer {
            id,
            label: name,
            duration_ms,
            remaining_ms: duration_ms,
            ends_at_ms: Some(ends_at_ms),
            status: TimerStatus::Running,
        });
        Ok(id)
    }

    pub fn pause_timer(&mut self, id: u64, now: ClockNow) -> Result<(), ClockError> {
        let timer = self.timer_mut(id)?;
        if timer.status != TimerStatus::Running {
            return Err(invalid("only a running timer can be paused"));
        }
        let remaining = timer.remaining(now.unix_ms);
        if remaining == 0 {
            return Err(invalid("timer is already due; tick it before pausing"));
        }
        timer.remaining_ms = remaining;
        timer.ends_at_ms = None;
        timer.status = TimerStatus::Paused;
        Ok(())
    }

    pub fn resume_timer(&mut self, id: u64, now: ClockNow) -> Result<(), ClockError> {
        let timer = self.timer_mut(id)?;
        if timer.status != TimerStatus::Paused || timer.remaining_ms == 0 {
            return Err(invalid("only a paused timer with time left can resume"));
        }
        timer.ends_at_ms = Some(
            now.unix_ms
                .checked_add(timer.remaining_ms)
                .ok_or_else(|| invalid("timer deadline is outside the supported range"))?,
        );
        timer.status = TimerStatus::Running;
        Ok(())
    }

    pub fn cancel_timer(&mut self, id: u64) -> Result<Timer, ClockError> {
        let index = self
            .timers
            .iter()
            .position(|timer| timer.id == id)
            .ok_or_else(|| invalid(format!("unknown timer {id}")))?;
        Ok(self.timers.remove(index))
    }

    pub fn add_alarm(
        &mut self,
        name: &str,
        at_unix_ms: u64,
        now: ClockNow,
    ) -> Result<u64, ClockError> {
        if at_unix_ms <= now.unix_ms {
            return Err(invalid("alarm time must be in the future"));
        }
        let name = label(name)?;
        let id = self.allocate_id()?;
        self.alarms.push(Alarm {
            id,
            label: name,
            at_unix_ms,
            fired: false,
            repeat: None,
        });
        Ok(id)
    }

    pub fn add_repeating_alarm(
        &mut self,
        name: &str,
        repeat: AlarmRepeat,
        now: ClockNow,
    ) -> Result<u64, ClockError> {
        let name = label(name)?;
        let at_unix_ms = next_alarm_occurrence(&repeat, now.unix_ms)?;
        let id = self.allocate_id()?;
        self.alarms.push(Alarm {
            id,
            label: name,
            at_unix_ms,
            fired: false,
            repeat: Some(repeat),
        });
        Ok(id)
    }

    pub fn cancel_alarm(&mut self, id: u64) -> Result<Alarm, ClockError> {
        let index = self
            .alarms
            .iter()
            .position(|alarm| alarm.id == id)
            .ok_or_else(|| invalid(format!("unknown alarm {id}")))?;
        Ok(self.alarms.remove(index))
    }

    pub fn start_stopwatch(&mut self, now: ClockNow) -> Result<(), ClockError> {
        if self.stopwatch.running() {
            return Err(invalid("stopwatch is already running"));
        }
        self.stopwatch.started_at_ms = Some(now.unix_ms);
        Ok(())
    }

    pub fn pause_stopwatch(&mut self, now: ClockNow) -> Result<(), ClockError> {
        let started = self
            .stopwatch
            .started_at_ms
            .take()
            .ok_or_else(|| invalid("stopwatch is not running"))?;
        self.stopwatch.accumulated_ms = self
            .stopwatch
            .accumulated_ms
            .saturating_add(now.unix_ms.saturating_sub(started));
        Ok(())
    }

    pub fn reset_stopwatch(&mut self) {
        self.stopwatch = Stopwatch::default();
    }

    fn due(&self, now: ClockNow) -> Vec<(u64, u64, FiredKind)> {
        let mut due = self
            .pending()
            .filter(|(deadline, _, _)| *deadline <= now.unix_ms)
            .collect::<Vec<_>>();
        due.sort_by_key(|(deadline, id, kind)| (*deadline, *id, *kind == FiredKind::Alarm));
        due
    }

    fn pending(&self) -> impl Iterator<Item = (u64, u64, FiredKind)> + '_ {
        let timers = self
            .timers
            .iter()
            .filter(|timer| timer.status == TimerStatus::Running)
            .filter_map(|timer| Some((timer.ends_at_ms?, timer.id, FiredKind::Timer)));
        let alarms = self
            .alarms
            .iter()
            .filter(|alarm| !alarm.fired)
            .map(|alarm| (alarm.at_unix_ms, alarm.id, FiredKind::Alarm));
        timers.chain(alarms)
    }

    fn describe(
        &self,
        deadline: u64,
        id: u64,
        kind: FiredKind,
    ) -> Result<(String, Notification), ClockError> {
        match kind {
            FiredKind::Timer => {
                let timer = self
                    .timers
                    .iter()
                    .find(|timer| timer.id == id)
                    .ok_or_else(|| invalid(format!("unknown timer {id}")))?;
                Ok((
                    timer.label.clone(),
                    notification(
                        "Timer finished",
                        &timer.label,
                        Severity::Warning,
                        format!("daily-timer-{id}"),
                    ),
                ))
            }
            FiredKind::Alarm => {
                let alarm = self
                    .alarms
                    .iter()
                    .find(|alarm| alarm.id == id)
                    .ok_or_else(|| invalid(format!("unknown alarm {id}")))?;
                let dedup = if alarm.repeat.is_some() {
                    format!("daily-alarm-{id}-{deadline}")
                } else {
                    format!("daily-alarm-{id}")
                };
                Ok((
                    alarm.label.clone(),
                    notification("Alarm", &alarm.label, Severity::Critical, dedup),
                ))
            }
        }
    }

    fn complete(&mut self, id: u64, kind: FiredKind, now: ClockNow) -> Result<(), ClockError> {
        match kind {
            FiredKind::Timer => {
                let timer = self.timer_mut(id)?;
                timer.status = TimerStatus::Completed;
                timer.remaining_ms = 0;
                timer.ends_at_ms = None;
            }
            FiredKind::Alarm => {
                let alarm = self
                    .alarms
                    .iter_mut()
                    .find(|alarm| alarm.id == id)
                    .ok_or_else(|| invalid(format!("unknown alarm {id}")))?;
                match &alarm.repeat {
                    Some(repeat) => {
                        alarm.at_unix_ms = next_alarm_occurrence(repeat, now.unix_ms)?;
                        alarm.fired = false;
                    }
                    None => alarm.fired = true,
                }
            }
        }
        Ok(())
    }

    /// What the system should show if Clock is closed, soonest first.
    pub fn upcoming(&self, now: ClockNow) -> Result<Vec<Scheduled>, ClockError> {
        let horizon = now.unix_ms + SCHEDULE_HORIZON_MS;
        let mut items = Vec::new();
        for (deadline, id, kind) in self.pending() {
            let repeat = self
                .alarms
                .iter()
                .find(|alarm| kind == FiredKind::Alarm && alarm.id == id)
                .and_then(|alarm| alarm.repeat.as_ref());
            let mut at = deadline;
            while at <= horizon {
                if at > now.unix_ms {
                    items.push(Scheduled {
                        at_unix_ms: at,
                        notification: self.describe(at, id, kind)?.1,
                    });
                }
                let Some(repeat) = repeat else { break };
                at = next_alarm_occurrence(repeat, at)?;
            }
        }
        Ok(schedule::soonest(items))
    }

    /// Marks items the system already showed while Clock was closed, so they
    /// do not ring a second time.
    pub fn settle(&mut self, now: ClockNow, handed: &HandedOff) -> Result<Vec<Fired>, ClockError> {
        let mut settled = Vec::new();
        for (deadline, id, kind) in self.due(now) {
            let (label, notification) = self.describe(deadline, id, kind)?;
            if handed.shown_by_system(&notification, deadline, now) {
                self.complete(id, kind, now)?;
                settled.push(Fired { id, label, kind });
            }
        }
        Ok(settled)
    }

    pub fn tick<B: DeliveryBackend>(
        &mut self,
        now: ClockNow,
        notifier: &mut Notifier<B>,
    ) -> Result<TickReport, ClockError> {
        let mut report = TickReport::default();
        for (deadline, id, kind) in self.due(now) {
            let (label, notification) = self.describe(deadline, id, kind)?;
            let receipt = notifier.notify(notification, now.notification_time())?;
            if matches!(receipt.outcome, Outcome::Failed(_)) {
                report.retry.push(label);
                continue;
            }
            self.complete(id, kind, now)?;
            report.fired.push(Fired { id, label, kind });
        }
        Ok(report)
    }

    pub fn load(path: &Path) -> Result<Self, ClockError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(ClockError::Io(error)),
        };
        let clock: Self = serde_json::from_slice(&bytes)
            .map_err(|error| ClockError::Format(error.to_string()))?;
        clock.validate()?;
        Ok(clock)
    }

    pub fn save(&self, path: &Path) -> Result<(), ClockError> {
        self.validate()?;
        let json = serde_json::to_vec_pretty(self)
            .map_err(|error| ClockError::Format(error.to_string()))?;
        atomic_write(path, &json).map_err(ClockError::Io)
    }

    fn validate(&self) -> Result<(), ClockError> {
        if self.format_version != STATE_VERSION {
            return Err(ClockError::Format(format!(
                "unsupported version {}",
                self.format_version
            )));
        }
        if self.next_id == 0 {
            return Err(ClockError::Format("next id is zero".into()));
        }
        for timer in &self.timers {
            label(&timer.label)?;
            if timer.id == 0
                || timer.id >= self.next_id
                || timer.duration_ms == 0
                || timer.duration_ms > MAX_DURATION_MS
                || (timer.status == TimerStatus::Running) != timer.ends_at_ms.is_some()
                || (timer.status == TimerStatus::Paused
                    && (timer.remaining_ms == 0 || timer.remaining_ms > timer.duration_ms))
                || (timer.status == TimerStatus::Completed && timer.remaining_ms != 0)
            {
                return Err(ClockError::Format(format!("invalid timer {}", timer.id)));
            }
        }
        for alarm in &self.alarms {
            label(&alarm.label)?;
            if alarm.id == 0 || alarm.id >= self.next_id {
                return Err(ClockError::Format(format!("invalid alarm {}", alarm.id)));
            }
            if let Some(repeat) = &alarm.repeat {
                validate_repeat(repeat)?;
            }
        }
        let mut ids = self
            .timers
            .iter()
            .map(|timer| timer.id)
            .chain(self.alarms.iter().map(|alarm| alarm.id))
            .collect::<Vec<_>>();
        ids.sort_unstable();
        if ids.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(ClockError::Format("duplicate timer or alarm id".into()));
        }
        if self.stopwatch.accumulated_ms > u64::MAX / 2 {
            return Err(ClockError::Format("stopwatch value is too large".into()));
        }
        Ok(())
    }

    fn allocate_id(&mut self) -> Result<u64, ClockError> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| invalid("timer and alarm id space is exhausted"))?;
        Ok(id)
    }

    fn timer_mut(&mut self, id: u64) -> Result<&mut Timer, ClockError> {
        self.timers
            .iter_mut()
            .find(|timer| timer.id == id)
            .ok_or_else(|| invalid(format!("unknown timer {id}")))
    }
}

fn notification(title: &str, body: &str, severity: Severity, key: String) -> Notification {
    Notification::new(
        Source::new("daily").expect("daily is a valid notification source"),
        severity,
        title,
    )
    .body(body)
    .dedup_key(key)
}
