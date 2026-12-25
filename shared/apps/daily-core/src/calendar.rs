use crate::clock::ClockNow;
use crate::schedule::{self, HandedOff, SCHEDULE_HORIZON_MS};
use crate::storage::{atomic_create, atomic_write};
use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc,
};
use chrono_tz::Tz;
use notifications_core::{
    DeliveryBackend, Notification, NotificationError, Notifier, Outcome, Scheduled, Severity,
    Source,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_EVENT_FILE_BYTES: usize = 1024 * 1024;
pub const MAX_EVENTS: usize = 1024;
pub const MAX_OCCURRENCES: usize = 4096;
pub const MAX_RANGE_DAYS: i64 = 450;
pub const MAX_EVENT_DAYS: i64 = 31;
pub const MAX_REMINDER_MINUTES: u32 = 7 * 24 * 60;
const MAX_RECURRENCE_STEPS: u32 = 10_000;
const REMINDER_STATE_VERSION: u8 = 1;
const MAX_REMINDER_STATE_BYTES: usize = 256 * 1024;
static NEXT_UID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq)]
pub enum EventTime {
    Local(NaiveDateTime, Tz),
    Utc(DateTime<Utc>),
    /// A date with no time zone: a birthday is on the same date everywhere.
    AllDay(NaiveDate),
}

impl EventTime {
    pub fn naive(&self) -> NaiveDateTime {
        match self {
            Self::Local(naive, _) => *naive,
            Self::Utc(value) => value.naive_utc(),
            Self::AllDay(date) => date.and_time(NaiveTime::MIN),
        }
    }

    pub fn zone(&self) -> Option<Tz> {
        match self {
            Self::Local(_, zone) => Some(*zone),
            Self::Utc(_) | Self::AllDay(_) => None,
        }
    }

    /// `viewer` decides when an all-day event starts and is ignored otherwise.
    pub fn resolve(
        &self,
        naive: NaiveDateTime,
        viewer: Tz,
    ) -> Result<DateTime<Utc>, CalendarError> {
        match self {
            Self::Local(_, zone) => resolve_local(naive, *zone),
            Self::Utc(_) => Ok(Utc.from_utc_datetime(&naive)),
            Self::AllDay(_) => day_start(naive.date(), viewer),
        }
    }

    fn naive_in_range(&self, value: DateTime<Utc>, viewer: Tz) -> NaiveDateTime {
        match self {
            Self::Local(_, zone) => value.with_timezone(zone).naive_local(),
            Self::Utc(_) => value.naive_utc(),
            Self::AllDay(_) => value.with_timezone(&viewer).naive_local(),
        }
    }
}

pub fn resolve_local(naive: NaiveDateTime, zone: Tz) -> Result<DateTime<Utc>, CalendarError> {
    match zone.from_local_datetime(&naive) {
        LocalResult::Single(value) => Ok(value.with_timezone(&Utc)),
        LocalResult::Ambiguous(earlier, _) => Ok(earlier.with_timezone(&Utc)),
        LocalResult::None => Err(CalendarError::Invalid(format!(
            "local time {naive} does not exist in {zone}"
        ))),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Frequency {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_uppercase().as_str() {
            "DAILY" => Some(Self::Daily),
            "WEEKLY" => Some(Self::Weekly),
            "MONTHLY" => Some(Self::Monthly),
            "YEARLY" => Some(Self::Yearly),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "DAILY",
            Self::Weekly => "WEEKLY",
            Self::Monthly => "MONTHLY",
            Self::Yearly => "YEARLY",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecurrenceRule {
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<NaiveDateTime>,
    pub weekdays: BTreeSet<u32>,
}

impl Default for RecurrenceRule {
    fn default() -> Self {
        Self {
            interval: 1,
            count: None,
            until: None,
            weekdays: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recurrence {
    Once,
    Repeating {
        frequency: Frequency,
        rule: RecurrenceRule,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub uid: String,
    pub summary: String,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start: EventTime,
    pub end: EventTime,
    pub recurrence: Recurrence,
    pub reminder_minutes: Option<u32>,
}

impl Event {
    pub fn new(
        uid: impl Into<String>,
        summary: impl Into<String>,
        start: EventTime,
        end: EventTime,
    ) -> Self {
        Self {
            uid: uid.into(),
            summary: summary.into(),
            description: None,
            location: None,
            start,
            end,
            recurrence: Recurrence::Once,
            reminder_minutes: None,
        }
    }

    pub fn generate_uid() -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let counter = NEXT_UID.fetch_add(1, Ordering::Relaxed);
        format!("daily-{nanos}-{}-{counter}@local", std::process::id())
    }

    pub fn validate(&self) -> Result<(), CalendarError> {
        validate_uid(&self.uid)?;
        if self.summary.trim().is_empty() {
            return Err(CalendarError::Invalid("event summary is empty".into()));
        }
        validate_text(&self.summary, 1, 256, false, "summary")?;
        if let Some(description) = &self.description {
            validate_text(description, 0, 4096, true, "description")?;
        }
        if let Some(location) = &self.location {
            validate_text(location, 0, 1024, false, "location")?;
        }
        match (&self.start, &self.end) {
            (EventTime::Local(_, left), EventTime::Local(_, right)) if left != right => {
                return Err(CalendarError::Invalid(
                    "event start and end must use the same time zone".into(),
                ))
            }
            (EventTime::Local(_, _), EventTime::Local(_, _))
            | (EventTime::Utc(_), EventTime::Utc(_))
            | (EventTime::AllDay(_), EventTime::AllDay(_)) => {}
            _ => {
                return Err(CalendarError::Invalid(
                    "event start and end must both be local, both be UTC or both be all-day".into(),
                ))
            }
        }
        let duration = self.end.naive() - self.start.naive();
        if duration <= Duration::zero() || duration > Duration::days(MAX_EVENT_DAYS) {
            return Err(CalendarError::Invalid(format!(
                "event duration must be positive and at most {MAX_EVENT_DAYS} days"
            )));
        }
        self.start.resolve(self.start.naive(), Tz::UTC)?;
        self.end.resolve(self.end.naive(), Tz::UTC)?;
        if self
            .reminder_minutes
            .is_some_and(|minutes| minutes == 0 || minutes > MAX_REMINDER_MINUTES)
        {
            return Err(CalendarError::Invalid(format!(
                "reminder must be between 1 minute and {MAX_REMINDER_MINUTES} minutes"
            )));
        }
        if let Recurrence::Repeating { frequency, rule } = &self.recurrence {
            if rule.interval == 0 || rule.interval > 366 {
                return Err(CalendarError::Invalid(
                    "recurrence interval must be between 1 and 366".into(),
                ));
            }
            if rule
                .count
                .is_some_and(|count| count == 0 || count > MAX_RECURRENCE_STEPS)
            {
                return Err(CalendarError::Invalid(format!(
                    "recurrence count must be between 1 and {MAX_RECURRENCE_STEPS}"
                )));
            }
            if rule.count.is_some() && rule.until.is_some() {
                return Err(CalendarError::Invalid(
                    "recurrence COUNT and UNTIL cannot be combined".into(),
                ));
            }
            if rule.weekdays.iter().any(|day| *day > 6) {
                return Err(CalendarError::Invalid("invalid BYDAY weekday".into()));
            }
            if rule.until.is_some_and(|until| until < self.start.naive()) {
                return Err(CalendarError::Invalid(
                    "recurrence UNTIL is before DTSTART".into(),
                ));
            }
            if *frequency != Frequency::Weekly && !rule.weekdays.is_empty() {
                return Err(CalendarError::Invalid(
                    "BYDAY is supported only for weekly recurrence".into(),
                ));
            }
        }
        Ok(())
    }
}

fn validate_uid(uid: &str) -> Result<(), CalendarError> {
    if uid.is_empty()
        || uid.len() > 128
        || !uid
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'@'))
    {
        return Err(CalendarError::Invalid(
            "UID must be 1-128 ASCII letters, digits, '-', '_', '.', or '@'".into(),
        ));
    }
    Ok(())
}

fn validate_text(
    value: &str,
    minimum: usize,
    maximum: usize,
    multiline: bool,
    name: &str,
) -> Result<(), CalendarError> {
    let length = value.chars().count();
    if length < minimum
        || length > maximum
        || value.chars().any(|character| {
            character.is_control() && !(multiline && matches!(character, '\n' | '\r' | '\t'))
        })
    {
        return Err(CalendarError::Invalid(format!(
            "invalid {name}: expected {minimum}-{maximum} valid characters"
        )));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Occurrence {
    pub event: Event,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl Occurrence {
    pub fn all_day(&self) -> bool {
        matches!(self.event.start, EventTime::AllDay(_))
    }

    pub fn when(&self, timezone: Tz) -> String {
        let start = self.start.with_timezone(&timezone);
        let end = self.end.with_timezone(&timezone);
        if !self.all_day() {
            return format!(
                "{} — {}",
                start.format("%Y-%m-%d %H:%M %Z"),
                end.format("%Y-%m-%d %H:%M %Z")
            );
        }
        let first = start.date_naive();
        match end.date_naive().pred_opt() {
            Some(last) if last > first => format!("All day, {first} — {last}"),
            _ => "All day".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DayView {
    pub date: NaiveDate,
    pub events: Vec<Occurrence>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarView {
    pub timezone: Tz,
    pub days: Vec<DayView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub imported: usize,
    pub duplicates: usize,
    /// Why each event Calendar can't keep was left out.
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReminderReport {
    /// Shown by the system while Calendar was closed.
    pub settled: Vec<String>,
    pub notified: Vec<String>,
    pub retry: Vec<String>,
}

#[derive(Debug)]
pub enum CalendarError {
    Io(io::Error),
    Format(String),
    Invalid(String),
    Notification(NotificationError),
}

impl fmt::Display for CalendarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "calendar I/O error: {error}"),
            Self::Format(error) => write!(f, "calendar format error: {error}"),
            Self::Invalid(error) => write!(f, "invalid calendar operation: {error}"),
            Self::Notification(error) => write!(f, "notification error: {error}"),
        }
    }
}

impl std::error::Error for CalendarError {}

impl From<io::Error> for CalendarError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<NotificationError> for CalendarError {
    fn from(error: NotificationError) -> Self {
        Self::Notification(error)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReminderState {
    format_version: u8,
    fired: BTreeMap<String, u64>,
}

impl Default for ReminderState {
    fn default() -> Self {
        Self {
            format_version: REMINDER_STATE_VERSION,
            fired: BTreeMap::new(),
        }
    }
}

impl ReminderState {
    fn load(path: &Path) -> Result<Self, CalendarError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(CalendarError::Io(error)),
        };
        if bytes.len() > MAX_REMINDER_STATE_BYTES {
            return Err(CalendarError::Format(
                "reminder state is larger than 256 KiB".into(),
            ));
        }
        let state: Self = serde_json::from_slice(&bytes)
            .map_err(|error| CalendarError::Format(error.to_string()))?;
        if state.format_version != REMINDER_STATE_VERSION || state.fired.len() > MAX_OCCURRENCES {
            return Err(CalendarError::Format(
                "unsupported or oversized reminder state".into(),
            ));
        }
        Ok(state)
    }

    fn save(&self, path: &Path) -> Result<(), CalendarError> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| CalendarError::Format(error.to_string()))?;
        atomic_write(path, &bytes).map_err(CalendarError::Io)
    }
}

struct PendingReminder {
    key: String,
    at_ms: u64,
    end_ms: u64,
    summary: String,
    notification: Notification,
}

#[derive(Clone, Debug)]
pub struct Calendar {
    root: PathBuf,
    reminder_path: PathBuf,
    events: Vec<Event>,
    unreadable: Vec<String>,
    reminders: ReminderState,
}

impl Calendar {
    pub fn open(
        root: impl Into<PathBuf>,
        reminder_path: impl Into<PathBuf>,
    ) -> Result<Self, CalendarError> {
        let mut calendar = Self {
            root: root.into(),
            reminder_path: reminder_path.into(),
            events: Vec::new(),
            unreadable: Vec::new(),
            reminders: ReminderState::default(),
        };
        calendar.reload()?;
        Ok(calendar)
    }

    pub fn reload(&mut self) -> Result<(), CalendarError> {
        (self.events, self.unreadable) = load_events(&self.root)?;
        self.reminders = ReminderState::load(&self.reminder_path)?;
        Ok(())
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Files left out of the calendar, each with the reason.
    pub fn unreadable(&self) -> &[String] {
        &self.unreadable
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn add_event(&mut self, event: Event, now: DateTime<Utc>) -> Result<(), CalendarError> {
        event.validate()?;
        if self.events.iter().any(|existing| existing.uid == event.uid) {
            return Err(CalendarError::Invalid(format!(
                "event UID already exists: {}",
                event.uid
            )));
        }
        if self.events.len() >= MAX_EVENTS {
            return Err(CalendarError::Invalid(format!(
                "calendar is limited to {MAX_EVENTS} events"
            )));
        }
        let path = self.root.join(format!("{}.ics", event.uid));
        let text = crate::ics::export_events(std::slice::from_ref(&event), now)?;
        atomic_create(&path, text.as_bytes())?;
        self.events.push(event);
        self.events.sort_by(|left, right| left.uid.cmp(&right.uid));
        Ok(())
    }

    pub fn replace_event(&mut self, event: Event, now: DateTime<Utc>) -> Result<(), CalendarError> {
        event.validate()?;
        let index = self
            .events
            .iter()
            .position(|existing| existing.uid == event.uid)
            .ok_or_else(|| CalendarError::Invalid(format!("unknown event UID {}", event.uid)))?;
        let text = crate::ics::export_events(std::slice::from_ref(&event), now)?;
        atomic_write(
            &self.root.join(format!("{}.ics", event.uid)),
            text.as_bytes(),
        )?;
        self.events[index] = event;
        Ok(())
    }

    /// Moves the event's file to `.trash` beside it, repeats included.
    pub fn delete_event(&mut self, uid: &str) -> Result<Event, CalendarError> {
        let index = self
            .events
            .iter()
            .position(|event| event.uid == uid)
            .ok_or_else(|| CalendarError::Invalid(format!("unknown event UID {uid}")))?;
        let name = format!("{uid}.ics");
        let trash = self.root.join(".trash");
        fs::create_dir_all(&trash)?;
        let mut target = trash.join(&name);
        let mut suffix = 2;
        while target.exists() {
            target = trash.join(format!("{name}.{suffix}"));
            suffix += 1;
        }
        fs::rename(self.root.join(&name), target)?;
        Ok(self.events.remove(index))
    }

    pub fn import_ics(
        &mut self,
        text: &str,
        now: DateTime<Utc>,
    ) -> Result<ImportReport, CalendarError> {
        let (events, skipped) = crate::ics::import_each(text)?;
        let new_events = events
            .iter()
            .filter(|event| !self.events.iter().any(|existing| existing.uid == event.uid))
            .count();
        if self.events.len() + new_events > MAX_EVENTS {
            return Err(CalendarError::Invalid(format!(
                "import exceeds the {MAX_EVENTS}-event calendar limit; no events were written"
            )));
        }
        let mut report = ImportReport {
            skipped,
            ..ImportReport::default()
        };
        for event in events {
            if self.events.iter().any(|existing| existing.uid == event.uid) {
                report.duplicates += 1;
                continue;
            }
            self.add_event(event, now)?;
            report.imported += 1;
        }
        Ok(report)
    }

    pub fn import_file(
        &mut self,
        path: &Path,
        now: DateTime<Utc>,
    ) -> Result<ImportReport, CalendarError> {
        let bytes = fs::read(path)?;
        if bytes.len() > MAX_EVENT_FILE_BYTES {
            return Err(CalendarError::Invalid(
                "ICS import is larger than 1 MiB".into(),
            ));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| CalendarError::Format("ICS import is not UTF-8".into()))?;
        self.import_ics(&text, now)
    }

    pub fn export_ics(&self, now: DateTime<Utc>) -> Result<String, CalendarError> {
        crate::ics::export_events(&self.events, now)
    }

    pub fn export_file(&self, path: &Path, now: DateTime<Utc>) -> Result<(), CalendarError> {
        let text = self.export_ics(now)?;
        atomic_write(path, text.as_bytes()).map_err(CalendarError::Io)
    }

    pub fn occurrences_between(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        viewer: Tz,
    ) -> Result<Vec<Occurrence>, CalendarError> {
        if end <= start || end - start > Duration::days(MAX_RANGE_DAYS) {
            return Err(CalendarError::Invalid(format!(
                "occurrence range must be positive and at most {MAX_RANGE_DAYS} days"
            )));
        }
        let mut occurrences = Vec::new();
        for event in &self.events {
            expand_event(event, start, end, viewer, &mut occurrences)?;
            if occurrences.len() > MAX_OCCURRENCES {
                return Err(CalendarError::Invalid(format!(
                    "occurrence query exceeded {MAX_OCCURRENCES} results; narrow the range"
                )));
            }
        }
        occurrences.sort_by(|left, right| {
            left.start
                .cmp(&right.start)
                .then_with(|| left.event.uid.cmp(&right.event.uid))
        });
        Ok(occurrences)
    }

    pub fn day(&self, date: NaiveDate, timezone: Tz) -> Result<DayView, CalendarError> {
        Ok(self.view(date, date, timezone)?.days.remove(0))
    }

    pub fn week(&self, start: NaiveDate, timezone: Tz) -> Result<CalendarView, CalendarError> {
        let end = start
            .checked_add_signed(Duration::days(6))
            .ok_or_else(|| CalendarError::Invalid("week is outside the date range".into()))?;
        self.view(start, end, timezone)
    }

    pub fn month(
        &self,
        year: i32,
        month: u32,
        timezone: Tz,
    ) -> Result<CalendarView, CalendarError> {
        let start = NaiveDate::from_ymd_opt(year, month, 1)
            .ok_or_else(|| CalendarError::Invalid("invalid month".into()))?;
        let end = if month == 12 {
            NaiveDate::from_ymd_opt(year + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(year, month + 1, 1)
        }
        .and_then(|next| next.pred_opt())
        .ok_or_else(|| CalendarError::Invalid("month is outside the date range".into()))?;
        self.view(start, end, timezone)
    }

    pub fn date_range(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        timezone: Tz,
    ) -> Result<CalendarView, CalendarError> {
        self.view(start, end, timezone)
    }

    fn view(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        timezone: Tz,
    ) -> Result<CalendarView, CalendarError> {
        let mut dates = Vec::new();
        let mut date = start;
        while date <= end {
            if dates.len() >= 42 {
                return Err(CalendarError::Invalid("view is longer than 42 days".into()));
            }
            dates.push(date);
            date = date
                .succ_opt()
                .ok_or_else(|| CalendarError::Invalid("view is outside the date range".into()))?;
        }
        let (range_start, _) = day_bounds(dates[0], timezone)?;
        let (_, range_end) = day_bounds(dates[dates.len() - 1], timezone)?;
        let occurrences = self.occurrences_between(range_start, range_end, timezone)?;
        let mut days = Vec::new();
        for date in dates {
            let (day_start, day_end) = day_bounds(date, timezone)?;
            let events = occurrences
                .iter()
                .filter(|occurrence| occurrence.start < day_end && occurrence.end > day_start)
                .cloned()
                .collect();
            days.push(DayView { date, events });
        }
        Ok(CalendarView { timezone, days })
    }

    fn reminders(
        &self,
        now: ClockNow,
        timezone: Tz,
    ) -> Result<Vec<PendingReminder>, CalendarError> {
        let current = datetime_from_ms(now.unix_ms)?;
        // As far back as an event can last, as far ahead as one is handed over.
        let from = current - Duration::days(MAX_EVENT_DAYS + 7);
        let to = current
            + Duration::milliseconds(SCHEDULE_HORIZON_MS as i64)
            + Duration::minutes(i64::from(MAX_REMINDER_MINUTES) + 1);
        let mut occurrences = Vec::new();
        for event in &self.events {
            if event.reminder_minutes.is_some() {
                expand_event(event, from, to, timezone, &mut occurrences)?;
            }
        }
        let mut pending = Vec::new();
        for occurrence in occurrences {
            let Some(minutes) = occurrence.event.reminder_minutes else {
                continue;
            };
            let key = format!(
                "{}:{}:{}",
                occurrence.event.uid,
                occurrence.start.timestamp_millis(),
                minutes
            );
            if self.reminders.fired.contains_key(&key) {
                continue;
            }
            let at = occurrence.start - Duration::minutes(i64::from(minutes));
            let notification = Notification::new(
                Source::new("daily").expect("daily is a valid notification source"),
                Severity::Warning,
                "Event reminder",
            )
            .body(format!(
                "{} — {}",
                occurrence.event.summary,
                occurrence
                    .start
                    .with_timezone(&timezone)
                    .format(if occurrence.all_day() {
                        "%Y-%m-%d, all day"
                    } else {
                        "%Y-%m-%d %H:%M %Z"
                    })
            ))
            .dedup_key(format!("daily-event-reminder-{key}"));
            pending.push(PendingReminder {
                key,
                at_ms: at.timestamp_millis().max(0) as u64,
                end_ms: occurrence.end.timestamp_millis().max(0) as u64,
                summary: occurrence.event.summary,
                notification,
            });
        }
        Ok(pending)
    }

    /// What the system should show if Calendar is closed, soonest first.
    pub fn upcoming(&self, now: ClockNow, timezone: Tz) -> Result<Vec<Scheduled>, CalendarError> {
        let range = now.unix_ms + 1..=now.unix_ms + SCHEDULE_HORIZON_MS;
        Ok(schedule::soonest(
            self.reminders(now, timezone)?
                .into_iter()
                .filter(|reminder| range.contains(&reminder.at_ms))
                .map(|reminder| Scheduled {
                    at_unix_ms: reminder.at_ms,
                    notification: reminder.notification,
                })
                .collect(),
        ))
    }

    pub fn tick<B: DeliveryBackend>(
        &mut self,
        now: ClockNow,
        timezone: Tz,
        handed: &HandedOff,
        notifier: &mut Notifier<B>,
    ) -> Result<ReminderReport, CalendarError> {
        let current = datetime_from_ms(now.unix_ms)?;
        let mut report = ReminderReport::default();
        let mut changed = false;
        for reminder in self.reminders(now, timezone)? {
            if reminder.at_ms > now.unix_ms {
                continue;
            }
            let shown = handed.shown_by_system(&reminder.notification, reminder.at_ms, now);
            if shown {
                report.settled.push(reminder.summary);
            } else if reminder.end_ms > now.unix_ms {
                let receipt = notifier.notify(reminder.notification, now.notification_time())?;
                if matches!(receipt.outcome, Outcome::Failed(_)) {
                    report.retry.push(reminder.summary);
                    continue;
                }
                report.notified.push(reminder.summary);
            }
            self.reminders.fired.insert(reminder.key, reminder.end_ms);
            changed = true;
        }
        let prune_before = (current - Duration::days(40)).timestamp_millis().max(0) as u64;
        let before = self.reminders.fired.len();
        self.reminders
            .fired
            .retain(|_, expiry| *expiry >= prune_before);
        changed |= before != self.reminders.fired.len();
        if self.reminders.fired.len() > MAX_OCCURRENCES {
            return Err(CalendarError::Invalid(
                "reminder receipt state is full".into(),
            ));
        }
        if changed {
            self.reminders.save(&self.reminder_path)?;
        }
        Ok(report)
    }
}

/// The events, and why each file that can't be read was left out.
fn load_events(root: &Path) -> Result<(Vec<Event>, Vec<String>), CalendarError> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Vec::new(), Vec::new()))
        }
        Err(error) => return Err(CalendarError::Io(error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".ics") {
            paths.push(entry.path());
        }
        if paths.len() > MAX_EVENTS {
            return Err(CalendarError::Invalid(format!(
                "calendar is limited to {MAX_EVENTS} files"
            )));
        }
    }
    paths.sort();
    let mut events = Vec::new();
    let mut unreadable = Vec::new();
    let mut uids = BTreeSet::new();
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let file_events = match read_events(&path) {
            Ok(events) => events,
            Err(error) => {
                unreadable.push(format!("{name}: {error}"));
                continue;
            }
        };
        for event in file_events {
            if uids.insert(event.uid.clone()) {
                events.push(event);
            } else {
                unreadable.push(format!("{name}: duplicate event UID {}", event.uid));
            }
        }
        if events.len() > MAX_EVENTS {
            return Err(CalendarError::Invalid(format!(
                "calendar is limited to {MAX_EVENTS} events"
            )));
        }
    }
    events.sort_by(|left, right| left.uid.cmp(&right.uid));
    Ok((events, unreadable))
}

fn read_events(path: &Path) -> Result<Vec<Event>, CalendarError> {
    let bytes = fs::read(path)?;
    let text =
        String::from_utf8(bytes).map_err(|_| CalendarError::Format("file is not UTF-8".into()))?;
    crate::ics::import_events(&text)
}

fn expand_event(
    event: &Event,
    range_start: DateTime<Utc>,
    range_end: DateTime<Utc>,
    viewer: Tz,
    output: &mut Vec<Occurrence>,
) -> Result<(), CalendarError> {
    let start = event.start.naive();
    let duration = event.end.naive() - start;
    let naive_range_start = event.start.naive_in_range(range_start, viewer);
    let naive_range_end = event.start.naive_in_range(range_end, viewer);
    match &event.recurrence {
        Recurrence::Once => {
            push_occurrence(
                event,
                start,
                duration,
                range_start,
                range_end,
                naive_range_start,
                naive_range_end,
                viewer,
                output,
            )?;
        }
        Recurrence::Repeating { frequency, rule } => {
            let mut emitted = 0u32;
            let mut completed = false;
            match frequency {
                Frequency::Weekly => {
                    for offset in 0..MAX_RECURRENCE_STEPS {
                        let candidate = start
                            .checked_add_signed(Duration::days(i64::from(offset)))
                            .ok_or_else(|| {
                                CalendarError::Invalid("recurrence date overflow".into())
                            })?;
                        if candidate >= naive_range_end
                            || rule.until.is_some_and(|until| candidate > until)
                        {
                            completed = true;
                            break;
                        }
                        if !weekly_matches(start, candidate, rule) {
                            continue;
                        }
                        if rule.count.is_some_and(|count| emitted >= count) {
                            completed = true;
                            break;
                        }
                        emitted += 1;
                        push_occurrence(
                            event,
                            candidate,
                            duration,
                            range_start,
                            range_end,
                            naive_range_start,
                            naive_range_end,
                            viewer,
                            output,
                        )?;
                    }
                }
                Frequency::Daily | Frequency::Monthly | Frequency::Yearly => {
                    for index in 0..MAX_RECURRENCE_STEPS {
                        let steps = index.saturating_mul(rule.interval);
                        let candidate = match frequency {
                            Frequency::Daily => {
                                start.checked_add_signed(Duration::days(i64::from(steps)))
                            }
                            Frequency::Monthly => add_months(start, steps as i32, true),
                            Frequency::Yearly => {
                                add_months(start, (steps as i32).saturating_mul(12), false)
                            }
                            Frequency::Weekly => unreachable!(),
                        };
                        let Some(candidate) = candidate else {
                            continue;
                        };
                        if candidate >= naive_range_end
                            || rule.until.is_some_and(|until| candidate > until)
                        {
                            completed = true;
                            break;
                        }
                        if rule.count.is_some_and(|count| emitted >= count) {
                            completed = true;
                            break;
                        }
                        emitted += 1;
                        push_occurrence(
                            event,
                            candidate,
                            duration,
                            range_start,
                            range_end,
                            naive_range_start,
                            naive_range_end,
                            viewer,
                            output,
                        )?;
                    }
                }
            }
            if !completed {
                return Err(CalendarError::Invalid(format!(
                    "recurrence expansion limit reached for {}",
                    event.uid
                )));
            }
        }
    }
    Ok(())
}

fn weekly_matches(start: NaiveDateTime, candidate: NaiveDateTime, rule: &RecurrenceRule) -> bool {
    let weekday = candidate.weekday().num_days_from_monday();
    if rule.weekdays.is_empty() {
        if candidate.weekday() != start.weekday() {
            return false;
        }
    } else if !rule.weekdays.contains(&weekday) {
        return false;
    }
    let start_week =
        start.date() - Duration::days(i64::from(start.weekday().num_days_from_monday()));
    let candidate_week =
        candidate.date() - Duration::days(i64::from(candidate.weekday().num_days_from_monday()));
    let weeks = (candidate_week - start_week).num_weeks();
    weeks >= 0 && weeks % i64::from(rule.interval) == 0
}

fn add_months(start: NaiveDateTime, months: i32, clamp_day: bool) -> Option<NaiveDateTime> {
    let total = start
        .year()
        .checked_mul(12)?
        .checked_add(start.month0() as i32)?
        .checked_add(months)?;
    let year = total.div_euclid(12);
    let month = total.rem_euclid(12) as u32 + 1;
    let day = if clamp_day {
        start.day().min(days_in_month(year, month))
    } else {
        start.day()
    };
    NaiveDate::from_ymd_opt(year, month, day).map(|date| date.and_time(start.time()))
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .and_then(|date| date.pred_opt())
        .map(|date| date.day())
        .unwrap_or(28)
}

#[allow(clippy::too_many_arguments)]
fn push_occurrence(
    event: &Event,
    candidate: NaiveDateTime,
    duration: Duration,
    range_start: DateTime<Utc>,
    range_end: DateTime<Utc>,
    naive_range_start: NaiveDateTime,
    naive_range_end: NaiveDateTime,
    viewer: Tz,
    output: &mut Vec<Occurrence>,
) -> Result<(), CalendarError> {
    let candidate_end = candidate
        .checked_add_signed(duration)
        .ok_or_else(|| CalendarError::Invalid("occurrence end overflow".into()))?;
    if candidate >= naive_range_end || candidate_end <= naive_range_start {
        return Ok(());
    }
    // A repeat can land in the hour that spring skips: it moves on an hour.
    let resolve = |time: &EventTime, naive: NaiveDateTime| {
        time.resolve(naive, viewer)
            .or_else(|_| time.resolve(naive + Duration::hours(1), viewer))
    };
    let start = resolve(&event.start, candidate)?;
    let mut end = resolve(&event.end, candidate_end)?;
    if end <= start {
        end = start + duration;
    }
    if start >= range_end || end <= range_start {
        return Ok(());
    }
    output.push(Occurrence {
        event: event.clone(),
        start,
        end,
    });
    Ok(())
}

/// Midnight, or the first hour that exists where clocks skip midnight.
fn day_start(date: NaiveDate, timezone: Tz) -> Result<DateTime<Utc>, CalendarError> {
    let midnight = date.and_time(NaiveTime::MIN);
    resolve_local(midnight, timezone)
        .or_else(|_| resolve_local(midnight + Duration::hours(1), timezone))
}

pub fn day_bounds(
    date: NaiveDate,
    timezone: Tz,
) -> Result<(DateTime<Utc>, DateTime<Utc>), CalendarError> {
    let next = date
        .succ_opt()
        .ok_or_else(|| CalendarError::Invalid("day is outside the date range".into()))?;
    Ok((day_start(date, timezone)?, day_start(next, timezone)?))
}

pub fn datetime_from_ms(unix_ms: u64) -> Result<DateTime<Utc>, CalendarError> {
    let millis = i64::try_from(unix_ms)
        .map_err(|_| CalendarError::Invalid("Unix timestamp is too large".into()))?;
    DateTime::from_timestamp_millis(millis)
        .ok_or_else(|| CalendarError::Invalid("Unix timestamp is outside the date range".into()))
}
