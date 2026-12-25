use crate::app::Config;
use crate::app::DailyError;
use crate::calendar::{datetime_from_ms, Calendar};
use crate::clock::{Clock, ClockNow};
use chrono_tz::Tz;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TodayEntryKind {
    Event,
    Alarm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodayEntry {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub kind: TodayEntryKind,
    pub start_unix_ms: i64,
}

pub fn today(config: &Config, now: ClockNow, timezone: Tz) -> Result<Vec<TodayEntry>, DailyError> {
    let current = datetime_from_ms(now.unix_ms)?;
    let date = current.with_timezone(&timezone).date_naive();
    let calendar = Calendar::open(config.calendar_root(), config.reminder_path())?;
    let day = calendar.day(date, timezone)?;
    let mut entries = Vec::new();
    for occurrence in day.events {
        entries.push(TodayEntry {
            id: format!(
                "daily-event:{}:{}",
                occurrence.event.uid,
                occurrence.start.timestamp_millis()
            ),
            title: occurrence.event.summary.clone(),
            subtitle: format!(
                "Event · {} · {}",
                if occurrence.all_day() {
                    occurrence.when(timezone)
                } else {
                    occurrence
                        .start
                        .with_timezone(&timezone)
                        .format("%Y-%m-%d %H:%M %Z")
                        .to_string()
                },
                timezone
            ),
            kind: TodayEntryKind::Event,
            start_unix_ms: occurrence.start.timestamp_millis(),
        });
    }
    let clock = Clock::load(&config.clock_path())?;
    for alarm in clock.alarms() {
        let start = datetime_from_ms(alarm.at_unix_ms)?;
        let local = start.with_timezone(&timezone);
        if local.date_naive() != date {
            continue;
        }
        entries.push(TodayEntry {
            id: format!("daily-alarm:{}", alarm.id),
            title: alarm.label.clone(),
            subtitle: format!(
                "Alarm · {} · {}",
                local.format("%Y-%m-%d %H:%M %Z"),
                if alarm.repeat.is_some() {
                    "repeating"
                } else if alarm.fired {
                    "fired"
                } else {
                    "pending"
                }
            ),
            kind: TodayEntryKind::Alarm,
            start_unix_ms: alarm.at_unix_ms as i64,
        });
    }
    entries.sort_by(|left, right| {
        left.start_unix_ms
            .cmp(&right.start_unix_ms)
            .then_with(|| left.kind.cmp(&right.kind))
            .then_with(|| left.id.cmp(&right.id))
    });
    entries.truncate(64);
    Ok(entries)
}
