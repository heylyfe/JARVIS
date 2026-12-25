mod common;

use chrono::NaiveDate;
use chrono_tz::Tz;
use common::{at, config as test_config, notifier, TestDir};
use daily_core::app::{parse_command, Command, Daily};
use daily_core::calendar::{Calendar, Event, EventTime, Frequency};
use daily_core::clock::Clock;
use daily_core::today::{today, TodayEntryKind};
use std::path::Path;

fn naive(value: &str) -> chrono::NaiveDateTime {
    chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M").unwrap()
}

fn utc(value: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&chrono::Utc)
}

fn clock_now(value: &str) -> daily_core::ClockNow {
    daily_core::ClockNow {
        unix_ms: utc(value).timestamp_millis() as u64,
        local_minute: 12 * 60,
    }
}

fn add_event(config: &daily_core::app::Config, start: &str, end: &str, zone: Tz) {
    let mut calendar = Calendar::open(config.calendar_root(), config.reminder_path()).unwrap();
    calendar
        .add_event(
            Event::new(
                "today-event",
                "Tokyo planning",
                EventTime::Local(naive(start), zone),
                EventTime::Local(naive(end), zone),
            ),
            utc("2026-01-01T00:00:00Z"),
        )
        .unwrap();
}

#[test]
fn today_combines_events_and_alarms_in_the_requested_zone() {
    let dir = TestDir::new("today-zones");
    let config = test_config(dir.path());
    let tokyo: Tz = "Asia/Tokyo".parse().unwrap();
    let new_york: Tz = "America/New_York".parse().unwrap();
    add_event(&config, "2026-01-15T09:00", "2026-01-15T10:00", tokyo);
    let mut clock = Clock::default();
    clock
        .add_alarm(
            "Later alarm",
            utc("2026-01-15T12:00:00Z").timestamp_millis() as u64,
            at(0),
        )
        .unwrap();
    clock.save(&config.clock_path()).unwrap();
    let now = clock_now("2026-01-15T00:30:00Z");

    let tokyo_entries = today(&config, now, tokyo).unwrap();
    assert_eq!(tokyo_entries.len(), 2);
    assert_eq!(tokyo_entries[0].kind, TodayEntryKind::Event);
    assert_eq!(tokyo_entries[1].kind, TodayEntryKind::Alarm);
    assert!(tokyo_entries[1].subtitle.contains("pending"));

    let new_york_entries = today(&config, now, new_york).unwrap();
    assert_eq!(new_york_entries.len(), 1);
    assert_eq!(new_york_entries[0].kind, TodayEntryKind::Event);
    assert!(new_york_entries[0].subtitle.contains("2026-01-14 19:00"));
}

#[test]
fn calendar_commands_parse_and_execute_end_to_end() {
    assert_eq!(
        parse_command("calendar week 2026-01-12").unwrap(),
        Command::CalendarWeek(NaiveDate::from_ymd_opt(2026, 1, 12).unwrap())
    );
    assert_eq!(
        parse_command("calendar month 2026-01").unwrap(),
        Command::CalendarMonth(2026, 1)
    );
    assert_eq!(
        parse_command("event repeat abc WEEKLY 2").unwrap(),
        Command::EventRepeat {
            uid: "abc".into(),
            frequency: Frequency::Weekly,
            interval: 2,
        }
    );
    assert!(parse_command("event add bad").is_err());

    let dir = TestDir::new("calendar-commands");
    let config = test_config(dir.path());
    let mut app = Daily::load(config.clone(), notifier()).unwrap();
    let response = app
        .execute_with_zone(
            Command::EventAdd {
                start: naive("2026-01-15T10:00"),
                end: naive("2026-01-15T11:00"),
                timezone: chrono_tz::Tz::UTC,
                summary: "Command event".into(),
            },
            "",
            clock_now("2026-01-15T09:00:00Z"),
            chrono_tz::Tz::UTC,
        )
        .unwrap();
    let uid = response.lines[0]
        .strip_prefix("created event ")
        .unwrap()
        .to_owned();
    app.execute_with_zone(
        Command::EventRepeat {
            uid: uid.clone(),
            frequency: Frequency::Daily,
            interval: 2,
        },
        "",
        clock_now("2026-01-15T09:00:00Z"),
        chrono_tz::Tz::UTC,
    )
    .unwrap();
    app.execute_with_zone(
        Command::EventReminder {
            uid: uid.clone(),
            minutes: 15,
        },
        "",
        clock_now("2026-01-15T09:00:00Z"),
        chrono_tz::Tz::UTC,
    )
    .unwrap();
    let view = app
        .execute_with_zone(
            Command::CalendarWeek(NaiveDate::from_ymd_opt(2026, 1, 12).unwrap()),
            "",
            clock_now("2026-01-15T09:00:00Z"),
            chrono_tz::Tz::UTC,
        )
        .unwrap();
    assert!(view.lines.iter().any(|line| line.contains("Command event")));

    let export = dir.path().join("export.ics");
    app.execute_with_zone(
        Command::CalendarExport(export.clone()),
        "",
        clock_now("2026-01-15T09:00:00Z"),
        chrono_tz::Tz::UTC,
    )
    .unwrap();
    let other = test_config(&dir.path().join("other"));
    let mut imported = Daily::load(other, notifier()).unwrap();
    let report = imported
        .execute_with_zone(
            Command::CalendarImport(export),
            "",
            clock_now("2026-01-15T09:00:00Z"),
            chrono_tz::Tz::UTC,
        )
        .unwrap();
    assert!(report.lines[0].contains("imported 1"));

    let response = app
        .execute_with_zone(
            Command::Tick,
            "",
            clock_now("2026-01-15T09:45:00Z"),
            chrono_tz::Tz::UTC,
        )
        .unwrap();
    assert!(response
        .lines
        .iter()
        .any(|line| line.contains("event reminder")));
    assert_eq!(app.notifier().backend().shown.len(), 1);
}

#[test]
fn clock_and_calendar_ticks_are_independent() {
    let dir = TestDir::new("independent-ticks");
    let config = test_config(dir.path());
    let mut app = Daily::load(config.clone(), notifier()).unwrap();
    add_event(
        &config,
        "2026-01-15T10:00",
        "2026-01-15T11:00",
        chrono_tz::Tz::UTC,
    );
    let mut calendar = Calendar::open(config.calendar_root(), config.reminder_path()).unwrap();
    let mut event = calendar.events()[0].clone();
    event.reminder_minutes = Some(15);
    calendar
        .replace_event(event, utc("2026-01-15T09:00:00Z"))
        .unwrap();
    app.execute_with_zone(
        Command::CalendarToday,
        "",
        clock_now("2026-01-15T09:45:00Z"),
        chrono_tz::Tz::UTC,
    )
    .unwrap();

    assert!(app
        .tick_clock(clock_now("2026-01-15T09:45:00Z"))
        .unwrap()
        .is_empty());
    assert!(app.notifier().backend().shown.is_empty());
    assert_eq!(
        app.tick_calendar(clock_now("2026-01-15T09:45:00Z"), chrono_tz::Tz::UTC)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(app.notifier().backend().shown.len(), 1);
}

#[test]
fn today_reads_plain_files_without_creating_a_calendar() {
    let dir = TestDir::new("today-empty");
    let config = test_config(dir.path());
    let entries = today(
        &config,
        clock_now("2026-01-15T00:30:00Z"),
        chrono_tz::Tz::UTC,
    )
    .unwrap();
    assert!(entries.is_empty());
    assert!(!config.calendar_root().exists());
    assert!(!Path::new(&config.reminder_path()).exists());
}
