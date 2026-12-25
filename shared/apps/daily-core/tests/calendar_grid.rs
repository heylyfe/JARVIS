mod common;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Tz;
use common::TestDir;
use daily_core::calendar::{Calendar, Event, EventTime, Frequency, Recurrence, RecurrenceRule};
use daily_core::calendar_grid::{CalendarGrid, CalendarGridKind};

fn date(value: &str) -> NaiveDate {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
}

fn naive(value: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M").unwrap()
}

fn utc(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&Utc)
}

fn calendar(root: &std::path::Path) -> Calendar {
    Calendar::open(root.join("events"), root.join("reminders.json")).unwrap()
}

fn add(calendar: &mut Calendar, event: Event) {
    calendar
        .add_event(event, utc("2026-01-01T00:00:00Z"))
        .unwrap();
}

#[test]
fn month_is_six_monday_first_weeks_with_muted_days_today_and_event_details() {
    let dir = TestDir::new("grid-month");
    let mut calendar = calendar(dir.path());
    for (uid, start, end) in [
        ("grid-event", "2026-01-15T09:00:00Z", "2026-01-15T10:00:00Z"),
        (
            "grid-event-2",
            "2026-01-15T11:00:00Z",
            "2026-01-15T12:00:00Z",
        ),
        (
            "outside-event",
            "2026-02-01T09:00:00Z",
            "2026-02-01T10:00:00Z",
        ),
    ] {
        add(
            &mut calendar,
            Event::new(
                uid,
                format!("Event {uid}"),
                EventTime::Utc(utc(start)),
                EventTime::Utc(utc(end)),
            ),
        );
    }

    let grid = CalendarGrid::month(&calendar, 2026, 1, Tz::UTC, date("2026-01-15")).unwrap();

    assert_eq!(grid.kind, CalendarGridKind::Month);
    assert_eq!(grid.cells.len(), 42);
    assert_eq!(grid.cells[0].date, date("2025-12-29"));
    assert_eq!(grid.cells[41].date, date("2026-02-08"));
    assert!(!grid.cells[0].in_month);
    assert!(grid.cells[3].in_month);
    assert_eq!(grid.cells[3].date, date("2026-01-01"));
    assert_eq!(
        grid.cells
            .iter()
            .filter(|cell| cell.is_today)
            .map(|cell| cell.date)
            .collect::<Vec<_>>(),
        [date("2026-01-15")]
    );
    let event_day = grid.cell(date("2026-01-15")).unwrap();
    assert_eq!(event_day.events.len(), 2);
    assert_eq!(event_day.events[0].event.summary, "Event grid-event");
    let outside = grid.cell(date("2026-02-01")).unwrap();
    assert!(!outside.in_month);
    assert_eq!(outside.events.len(), 1);

    let february = CalendarGrid::month(&calendar, 2026, 2, Tz::UTC, date("2026-02-01")).unwrap();
    assert_eq!(february.cells.len(), 42);
    assert_eq!(february.cells[0].date, date("2026-01-26"));
    assert_eq!(february.cells[41].date, date("2026-03-08"));
}

#[test]
fn week_normalizes_to_monday_and_keeps_cross_month_days_visible() {
    let dir = TestDir::new("grid-week");
    let calendar = calendar(dir.path());
    let grid =
        CalendarGrid::week(&calendar, date("2026-01-14"), Tz::UTC, date("2026-01-14")).unwrap();
    assert_eq!(grid.kind, CalendarGridKind::Week);
    assert_eq!(grid.anchor, date("2026-01-12"));
    assert_eq!(grid.cells.len(), 7);
    assert_eq!(grid.cells[6].date, date("2026-01-18"));

    let cross_month =
        CalendarGrid::week(&calendar, date("2026-01-31"), Tz::UTC, date("2026-02-01")).unwrap();
    assert_eq!(cross_month.anchor, date("2026-01-26"));
    assert_eq!(cross_month.cells[6].date, date("2026-02-01"));
    assert!(cross_month.cells.iter().all(|cell| cell.in_month));
    assert!(cross_month.cells[6].is_today);
}

#[test]
fn repeating_event_grid_preserves_local_time_across_dst() {
    let dir = TestDir::new("grid-dst");
    let mut calendar = calendar(dir.path());
    let zone: Tz = "America/New_York".parse().unwrap();
    let mut event = Event::new(
        "dst-grid",
        "DST grid",
        EventTime::Local(naive("2026-03-07T01:30"), zone),
        EventTime::Local(naive("2026-03-07T01:45"), zone),
    );
    event.recurrence = Recurrence::Repeating {
        frequency: Frequency::Daily,
        rule: RecurrenceRule {
            count: Some(4),
            ..RecurrenceRule::default()
        },
    };
    add(&mut calendar, event);

    let before =
        CalendarGrid::week(&calendar, date("2026-03-08"), zone, date("2026-03-08")).unwrap();
    let after =
        CalendarGrid::week(&calendar, date("2026-03-09"), zone, date("2026-03-09")).unwrap();
    assert_eq!(
        before.cell(date("2026-03-08")).unwrap().events[0].start,
        utc("2026-03-08T06:30:00Z")
    );
    assert_eq!(
        after.cell(date("2026-03-09")).unwrap().events[0].start,
        utc("2026-03-09T05:30:00Z")
    );
    assert_eq!(
        after.cell(date("2026-03-09")).unwrap().events[0]
            .start
            .with_timezone(&zone)
            .format("%H:%M")
            .to_string(),
        "01:30"
    );
}
