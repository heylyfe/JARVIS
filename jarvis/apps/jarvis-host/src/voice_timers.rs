//! Local voice timers and reminders. Small, strict English grammar:
//! `set a timer for 20 minutes`, `set a timer for an hour and a half`,
//! `remind me at 4 to call mum`, `cancel the timer` and `cancel all`.
//! They are saved as JSON beside Jarvis's settings file and keep working
//! after a settings reload or a host restart.

use chrono::{DateTime, Duration as ChronoDuration, Local, TimeZone};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_MINUTES: u32 = 24 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerKind {
    Timer,
    Reminder,
}

impl TimerKind {
    fn key(self) -> &'static str {
        match self {
            Self::Timer => "timer",
            Self::Reminder => "reminder",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "timer" => Some(Self::Timer),
            "reminder" => Some(Self::Reminder),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerEntry {
    pub id: u64,
    pub kind: TimerKind,
    pub label: String,
    pub due_ms: i64,
    pub created_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimerIntent {
    Add {
        kind: TimerKind,
        label: String,
        due_ms: i64,
    },
    CancelOne {
        kind: Option<TimerKind>,
    },
    CancelAll,
    Invalid {
        message: String,
    },
}

#[derive(Clone, Debug)]
pub struct TimerAlert {
    pub pill: String,
    pub speech: String,
}

/// The timer file in the Jarvis settings folder.
pub fn timers_path(settings_file: &Path) -> PathBuf {
    settings_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("voice-timers.json")
}

/// The strict voice parser. `None` means the words are not a timer command.
pub fn parse(text: &str, now: DateTime<Local>) -> Option<TimerIntent> {
    let said = crate::quick_answers::asked(text);
    let said = said.as_str();
    let now_ms = now.timestamp_millis();
    if matches!(
        said,
        "cancel the timer"
            | "cancel timer"
            | "cancel my timer"
            | "cancel the timers"
            | "cancel the reminders"
            | "cancel the reminder"
            | "cancel reminder"
            | "cancel my reminder"
    ) {
        let kind = if said.contains("reminder") {
            Some(TimerKind::Reminder)
        } else if said.contains("timer") {
            Some(TimerKind::Timer)
        } else {
            None
        };
        return Some(TimerIntent::CancelOne { kind });
    }
    if matches!(
        said,
        "cancel all"
            | "cancel all timers"
            | "cancel all the timers"
            | "cancel all my timers"
            | "cancel all reminders"
            | "cancel all the reminders"
            | "cancel everything"
    ) {
        return Some(TimerIntent::CancelAll);
    }
    if said == "cancel" {
        return Some(TimerIntent::CancelOne { kind: None });
    }
    for prefix in [
        "set a timer for ",
        "set timer for ",
        "start a timer for ",
        "start timer for ",
    ] {
        if let Some(rest) = said.strip_prefix(prefix) {
            return Some(match parse_duration(rest) {
                Some(minutes) => TimerIntent::Add {
                    kind: TimerKind::Timer,
                    label: String::new(),
                    due_ms: now_ms.saturating_add(i64::from(minutes) * 60_000),
                },
                None => invalid_timer(),
            });
        }
    }
    if said.starts_with("set a timer")
        || said.starts_with("set timer")
        || said.starts_with("start a timer")
        || said.starts_with("start timer")
    {
        return Some(invalid_timer());
    }
    if let Some(rest) = said.strip_prefix("remind me at ") {
        let Some((clock, label)) = rest.split_once(" to ") else {
            return Some(invalid_reminder());
        };
        let label = label.trim();
        if label.is_empty() {
            return Some(invalid_reminder());
        }
        return Some(match parse_clock(clock.trim(), now) {
            Some(due_ms) => TimerIntent::Add {
                kind: TimerKind::Reminder,
                label: label.to_string(),
                due_ms,
            },
            None => invalid_reminder(),
        });
    }
    if said.starts_with("remind me") {
        return Some(invalid_reminder());
    }
    None
}

fn invalid_timer() -> TimerIntent {
    TimerIntent::Invalid {
        message: "Say a timer like: set a timer for 20 minutes, or for an hour and a half."
            .to_string(),
    }
}

fn invalid_reminder() -> TimerIntent {
    TimerIntent::Invalid {
        message: "Say a reminder like: remind me at 4 to call mum.".to_string(),
    }
}

/// Minutes, hours, `an hour`, `half an hour` and `an hour and a half`.
fn parse_duration(text: &str) -> Option<u32> {
    let text = text.replace('-', " ");
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    if matches!(
        tokens.as_slice(),
        ["half", "hour"] | ["half", "an", "hour"] | ["half", "a", "hour"]
    ) {
        return Some(30);
    }
    let (first, rest) = take_number(&tokens)?;
    // "one and a half hours"
    if let Some(after) = strip_and_a_half(rest) {
        if let Some(after) = strip_hour_unit(after) {
            if after.is_empty() {
                return checked_minutes(first * 60 + 30);
            }
        }
    }
    if let Some(rest) = strip_hour_unit(rest) {
        if rest.is_empty() {
            return checked_minutes(first * 60);
        }
        if let Some(after) = strip_and_a_half(rest) {
            if after.is_empty() {
                return checked_minutes(first * 60 + 30);
            }
            return None;
        }
        let mut rest_tokens: Vec<&str> = rest.to_vec();
        if rest_tokens.first() == Some(&"and") {
            rest_tokens.remove(0);
        }
        let (minutes, after) = take_number(&rest_tokens)?;
        if is_minute_unit(after) && minutes > 0 {
            return checked_minutes(first * 60 + minutes);
        }
        return None;
    }
    let rest_tokens: Vec<&str> = rest.to_vec();
    if is_minute_unit(&rest_tokens) {
        return checked_minutes(first);
    }
    None
}

fn checked_minutes(minutes: u32) -> Option<u32> {
    (1..=MAX_MINUTES).contains(&minutes).then_some(minutes)
}

fn strip_hour_unit<'a>(tokens: &'a [&'a str]) -> Option<&'a [&'a str]> {
    match tokens.first()? {
        &"hour" | &"hours" | &"hr" | &"hrs" => Some(&tokens[1..]),
        _ => None,
    }
}

fn strip_and_a_half<'a>(tokens: &'a [&'a str]) -> Option<&'a [&'a str]> {
    match tokens {
        ["and", "a", "half", rest @ ..] => Some(rest),
        ["and", "half", rest @ ..] => Some(rest),
        _ => None,
    }
}

fn is_minute_unit(tokens: &[&str]) -> bool {
    matches!(
        tokens,
        ["minute"] | ["minutes"] | ["min"] | ["mins"]
    )
}

/// Reads a number written with digits or simple English words at the front.
fn take_number<'a, 'b>(tokens: &'a [&'b str]) -> Option<(u32, &'a [&'b str])> {
    let first = *tokens.first()?;
    if first.chars().all(|ch| ch.is_ascii_digit()) {
        let value: u32 = first.parse().ok()?;
        return (value > 0).then_some((value, &tokens[1..]));
    }
    if first == "a" || first == "an" {
        return Some((1, &tokens[1..]));
    }
    let (value, used) = if let Some(tens) = tens_word(first) {
        if let Some(second) = tokens.get(1).and_then(|word| small_word(word)) {
            if second < 10 {
                (tens + second, 2)
            } else {
                (tens, 1)
            }
        } else {
            (tens, 1)
        }
    } else {
        (small_word(first)?, 1)
    };
    Some((value, &tokens[used..]))
}

fn small_word(word: &str) -> Option<u32> {
    Some(match word {
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        "thirteen" => 13,
        "fourteen" => 14,
        "fifteen" => 15,
        "sixteen" => 16,
        "seventeen" => 17,
        "eighteen" => 18,
        "nineteen" => 19,
        _ => return None,
    })
}

fn tens_word(word: &str) -> Option<u32> {
    Some(match word {
        "twenty" => 20,
        "thirty" => 30,
        "forty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        _ => return None,
    })
}

/// `at 4`, `at 4:30`, `at 4 pm`, `at 4:30pm`, `at 16:00`.
fn parse_clock(text: &str, now: DateTime<Local>) -> Option<i64> {
    let mut text = text.trim().to_ascii_lowercase();
    let mut meridiem = None;
    for (suffix, value) in [
        (" am", "am"),
        (" pm", "pm"),
        ("am", "am"),
        ("pm", "pm"),
    ] {
        if let Some(rest) = text.strip_suffix(suffix) {
            meridiem = Some(value);
            text = rest.trim().to_string();
            break;
        }
    }
    if text.is_empty() || !text.chars().all(|ch| ch.is_ascii_digit() || ch == ':') {
        return None;
    }
    let (hour_text, minute_text) = match text.split_once(':') {
        Some((hour, minute)) => {
            if minute.is_empty() || minute.len() > 2 || minute.contains(':') {
                return None;
            }
            (hour, Some(minute))
        }
        None => (text.as_str(), None),
    };
    if hour_text.is_empty() || hour_text.len() > 2 {
        return None;
    }
    let hour: u32 = hour_text.parse().ok()?;
    let minute: u32 = match minute_text {
        Some(minute) => minute.parse().ok()?,
        None => 0,
    };
    if minute > 59 {
        return None;
    }
    let hours = match meridiem {
        Some("am") | Some("pm") => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            let base = hour % 12;
            Some(if meridiem == Some("pm") { base + 12 } else { base })
        }
        _ => match hour {
            // "4" can be 4 AM or 4 PM: take whichever comes first.
            1..=11 => {
                return next_local(now, hour, minute).into_iter().chain(next_local(now, hour + 12, minute)).min();
            }
            12 => {
                return next_local(now, 0, minute).into_iter().chain(next_local(now, 12, minute)).min();
            }
            13..=23 => Some(hour),
            _ => None,
        },
    }?;
    next_local(now, hours, minute)
}

fn next_local(now: DateTime<Local>, hour: u32, minute: u32) -> Option<i64> {
    for day in 0..=1 {
        let date = now.date_naive() + ChronoDuration::days(day);
        let naive = date.and_hms_opt(hour, minute, 0)?;
        let Some(local) = Local.from_local_datetime(&naive).earliest() else {
            continue;
        };
        if local.timestamp_millis() > now.timestamp_millis() {
            return Some(local.timestamp_millis());
        }
    }
    None
}

pub fn format_clock(ms: i64) -> String {
    let Some(local) = DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .map(|utc| utc.with_timezone(&Local))
    else {
        return "the set time".to_string();
    };
    let hour = local.format("%-I").to_string();
    format!("{hour}:{:02} {}", local.format("%M"), local.format("%p"))
}

pub fn human_duration(ms: i64) -> String {
    let minutes = ((ms.max(0) + 30_000) / 60_000).max(1);
    let hours = minutes / 60;
    let rest = minutes % 60;
    match (hours, rest) {
        (0, m) => format!("{m} minute{}", plural(m)),
        (1, 0) => "1 hour".to_string(),
        (h, 0) => format!("{h} hours"),
        (1, m) => format!("1 hour and {m} minute{}", plural(m)),
        (h, m) => format!("{h} hours and {m} minute{}", plural(m)),
    }
}

fn plural(value: i64) -> &'static str {
    if value == 1 {
        ""
    } else {
        "s"
    }
}

/// The text the pill shows for the soonest running timer or reminder.
pub fn countdown_text(timers: &[TimerEntry], now_ms: i64) -> Option<String> {
    let next = timers.iter().min_by_key(|timer| (timer.due_ms, timer.id))?;
    let remaining = (next.due_ms - now_ms).max(0) as u64;
    let seconds = remaining.div_ceil(1000);
    let time = if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            (seconds % 3600) / 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    };
    let label = match next.kind {
        TimerKind::Timer => "Timer",
        TimerKind::Reminder => "Reminder",
    };
    let more = timers.len().saturating_sub(1);
    Some(match more {
        0 => format!("{label} {time}"),
        n => format!("{label} {time} +{n}"),
    })
}

pub fn alert_for(entry: &TimerEntry) -> TimerAlert {
    match entry.kind {
        TimerKind::Timer => TimerAlert {
            pill: "Timer finished".to_string(),
            speech: "Timer finished.".to_string(),
        },
        TimerKind::Reminder => TimerAlert {
            pill: format!("Reminder: {}", entry.label),
            speech: format!("Reminder: {}.", entry.label.trim_end_matches('.')),
        },
    }
}

/// Timers saved beside the settings file. Overdue timers stay on disk until
/// the next host start fires them once.
#[derive(Clone, Debug)]
pub struct VoiceTimers {
    path: PathBuf,
    next_id: u64,
    timers: Vec<TimerEntry>,
}

impl VoiceTimers {
    /// An empty store, used when an old file could not be read.
    pub fn empty(path: PathBuf) -> Self {
        Self {
            path,
            next_id: 1,
            timers: Vec::new(),
        }
    }

    pub fn load(path: PathBuf) -> Result<Self, String> {
        let mut store = Self {
            path,
            next_id: 1,
            timers: Vec::new(),
        };
        let text = match fs::read_to_string(&store.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(error) => return Err(format!("could not read {}: {error}", store.path.display())),
        };
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| format!("{} is not valid JSON: {error}", store.path.display()))?;
        let list = value
            .get("timers")
            .and_then(Value::as_array)
            .ok_or_else(|| "voice-timers.json has no timers list".to_string())?;
        let mut max_id = 0u64;
        for item in list {
            let id = item.get("id").and_then(Value::as_u64).ok_or("timer has no id")?;
            let kind = item
                .get("kind")
                .and_then(Value::as_str)
                .and_then(TimerKind::parse)
                .ok_or("timer has no valid kind")?;
            let due_ms = item.get("due_ms").and_then(Value::as_i64).ok_or("timer has no due time")?;
            let created_ms = item.get("created_ms").and_then(Value::as_i64).unwrap_or(due_ms);
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            max_id = max_id.max(id);
            store.timers.push(TimerEntry {
                id,
                kind,
                label,
                due_ms,
                created_ms,
            });
        }
        store.next_id = max_id + 1;
        Ok(store)
    }

    pub fn add(
        &mut self,
        kind: TimerKind,
        label: String,
        due_ms: i64,
        created_ms: i64,
    ) -> Result<TimerEntry, String> {
        let entry = TimerEntry {
            id: self.next_id,
            kind,
            label,
            due_ms,
            created_ms,
        };
        self.next_id += 1;
        self.timers.push(entry.clone());
        self.save()?;
        Ok(entry)
    }

    pub fn cancel_one(&mut self, kind: Option<TimerKind>) -> Result<Option<TimerEntry>, String> {
        let found = self
            .timers
            .iter()
            .enumerate()
            .filter(|(_, timer)| kind.is_none_or(|wanted| timer.kind == wanted))
            .max_by_key(|(_, timer)| timer.id)
            .map(|(index, _)| index);
        let Some(index) = found else {
            return Ok(None);
        };
        let removed = self.timers.remove(index);
        self.save()?;
        Ok(Some(removed))
    }

    pub fn cancel_all(&mut self) -> Result<usize, String> {
        let count = self.timers.len();
        if count > 0 {
            self.timers.clear();
            self.save()?;
        }
        Ok(count)
    }

    /// Removes and saves every timer due at or before `now_ms`.
    pub fn take_due(&mut self, now_ms: i64) -> Result<Vec<TimerEntry>, String> {
        let mut due: Vec<TimerEntry> = self
            .timers
            .iter()
            .filter(|timer| timer.due_ms <= now_ms)
            .cloned()
            .collect();
        if due.is_empty() {
            return Ok(due);
        }
        self.timers.retain(|timer| timer.due_ms > now_ms);
        self.save()?;
        due.sort_by_key(|timer| (timer.due_ms, timer.id));
        Ok(due)
    }

    pub fn countdown(&self, now_ms: i64) -> Option<String> {
        countdown_text(&self.timers, now_ms)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.timers.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.timers.is_empty()
    }


    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        let value = json!({
            "version": 1,
            "timers": self.timers.iter().map(|timer| json!({
                "id": timer.id,
                "kind": timer.kind.key(),
                "label": timer.label,
                "due_ms": timer.due_ms,
                "created_ms": timer.created_ms,
            })).collect::<Vec<_>>(),
        });
        let mut tmp = self.path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?)
            .map_err(|error| format!("could not write {}: {error}", tmp.display()))?;
        fs::rename(&tmp, &self.path)
            .map_err(|error| format!("could not replace {}: {error}", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 6, 15, 15, 0, 0)
            .earliest()
            .expect("fixed local time")
    }

    fn add(intent: TimerIntent) -> (TimerKind, String, i64) {
        match intent {
            TimerIntent::Add { kind, label, due_ms } => (kind, label, due_ms),
            other => panic!("expected timer, got {other:?}"),
        }
    }

    #[test]
    fn parses_the_strict_timer_and_reminder_phrases() {
        let base = now().timestamp_millis();
        let (kind, _, due) = add(parse("Set a timer for 20 minutes.", now()).unwrap());
        assert_eq!(kind, TimerKind::Timer);
        assert_eq!(due, base + 20 * 60_000);

        let (_, _, due) = add(parse("set a timer for an hour and a half", now()).unwrap());
        assert_eq!(due, base + 90 * 60_000);
        let (_, _, due) = add(parse("set a timer for 1 hour and 30 minutes", now()).unwrap());
        assert_eq!(due, base + 90 * 60_000);
        let (_, _, due) = add(parse("set a timer for half an hour", now()).unwrap());
        assert_eq!(due, base + 30 * 60_000);
        let (_, _, due) = add(parse("set a timer for 90 minutes", now()).unwrap());
        assert_eq!(due, base + 90 * 60_000);
        let (_, _, due) = add(parse("set a timer for two hours", now()).unwrap());
        assert_eq!(due, base + 120 * 60_000);

        let (kind, label, due) = add(parse("remind me at 4 to call mum", now()).unwrap());
        assert_eq!(kind, TimerKind::Reminder);
        assert_eq!(label, "call mum");
        let at_4 = Local
            .with_ymd_and_hms(2026, 6, 15, 16, 0, 0)
            .earliest()
            .unwrap()
            .timestamp_millis();
        assert_eq!(due, at_4, "4 in the afternoon is the next 4 o'clock");

        let (_, label, due) = add(parse("remind me at 4:30 pm to call mum", now()).unwrap());
        assert_eq!(label, "call mum");
        assert_eq!(
            due,
            Local.with_ymd_and_hms(2026, 6, 15, 16, 30, 0).earliest().unwrap().timestamp_millis()
        );

        assert_eq!(
            parse("cancel the timer", now()),
            Some(TimerIntent::CancelOne { kind: Some(TimerKind::Timer) })
        );
        assert_eq!(parse("cancel all timers", now()), Some(TimerIntent::CancelAll));
        assert_eq!(parse("cancel all", now()), Some(TimerIntent::CancelAll));
        assert!(matches!(
            parse("set a timer for ten seconds", now()),
            Some(TimerIntent::Invalid { .. })
        ));
        assert!(matches!(
            parse("remind me at 25 to call mum", now()),
            Some(TimerIntent::Invalid { .. })
        ));
        assert!(matches!(
            parse("remind me to call mum", now()),
            Some(TimerIntent::Invalid { .. })
        ));
        assert_eq!(parse("what time is it", now()), None);
    }

    #[test]
    fn clock_times_wrap_to_the_next_day_and_handle_24_hour_times() {
        let evening = Local.with_ymd_and_hms(2026, 6, 15, 17, 0, 0).earliest().unwrap();
        let (_, _, due) = add(parse("remind me at 4 to call mum", evening).unwrap());
        assert_eq!(
            due,
            Local.with_ymd_and_hms(2026, 6, 16, 4, 0, 0).earliest().unwrap().timestamp_millis()
        );
        let (_, _, due) = add(parse("remind me at 16:00 to call mum", evening).unwrap());
        assert_eq!(
            due,
            Local.with_ymd_and_hms(2026, 6, 16, 16, 0, 0).earliest().unwrap().timestamp_millis()
        );
    }

    #[test]
    fn timers_survive_reload_missed_start_cancel_and_fire_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = timers_path(&dir.path().join("settings.json"));
        let base = 1_800_000_000_000i64;
        let mut store = VoiceTimers::load(path.clone()).unwrap();
        store.add(TimerKind::Timer, String::new(), base + 20 * 60_000, base).unwrap();
        store.add(TimerKind::Reminder, "call mum".into(), base + 60 * 60_000, base + 1).unwrap();

        // A reload keeps the remaining time from the clock.
        let reloaded = VoiceTimers::load(path.clone()).unwrap();
        assert_eq!(reloaded.len(), 2);
        assert_eq!(reloaded.countdown(base + 5 * 60_000).as_deref(), Some("Timer 15:00 +1"));

        // Reload after a restart past the due time: a missed timer fires once.
        let mut missed = VoiceTimers::load(path.clone()).unwrap();
        let due = missed.take_due(base + 60 * 60_000 + 5_000).unwrap();
        assert_eq!(due.len(), 2, "both overdue timers fire on the next start");
        assert_eq!(due[0].kind, TimerKind::Timer);
        assert_eq!(due[1].kind, TimerKind::Reminder);
        assert!(missed.take_due(base + 2 * 3_600_000).unwrap().is_empty());
        let after = VoiceTimers::load(path.clone()).unwrap();
        assert!(after.is_empty(), "fired timers are removed before speaking");

        // Cancel removes the latest, then cancel all removes the rest.
        let mut cancelled = VoiceTimers::load(path.clone()).unwrap();
        cancelled.add(TimerKind::Timer, String::new(), base + 600_000, base).unwrap();
        cancelled.add(TimerKind::Reminder, "call mum".into(), base + 900_000, base + 1).unwrap();
        assert_eq!(cancelled.cancel_one(Some(TimerKind::Timer)).unwrap().unwrap().kind, TimerKind::Timer);
        assert_eq!(cancelled.len(), 1);
        assert_eq!(cancelled.cancel_all().unwrap(), 1);
        assert_eq!(VoiceTimers::load(path.clone()).unwrap().len(), 0);

        assert_eq!(alert_for(&due[0]).speech, "Timer finished.");
        assert_eq!(alert_for(&due[1]).pill, "Reminder: call mum");
        assert_eq!(alert_for(&due[1]).speech, "Reminder: call mum.");
        assert_eq!(human_duration(90 * 60_000), "1 hour and 30 minutes");
    }

    #[test]
    fn countdown_uses_hours_for_long_timers() {
        let base = 1_800_000_000_000i64;
        let timers = vec![TimerEntry {
            id: 1,
            kind: TimerKind::Timer,
            label: String::new(),
            due_ms: base + 90 * 60_000,
            created_ms: base,
        }];
        assert_eq!(countdown_text(&timers, base).as_deref(), Some("Timer 1:30:00"));
        assert_eq!(countdown_text(&timers, base + 90 * 60_000 - 400).as_deref(), Some("Timer 00:01"));
        assert_eq!(countdown_text(&[], base), None);
    }
}
