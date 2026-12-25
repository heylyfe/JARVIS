mod common;

use common::{at, config, notifier, notifier_with_backend, TestDir};
use daily_core::app::{parse_command, Daily};
use daily_core::clock::TimerStatus;
use daily_core::schedule::GRACE_MS;
use notifications_core::FakeBackend;

const START: u64 = 1_800_000_000_000;

fn run(app: &mut Daily<FakeBackend>, line: &str, now: u64) -> Vec<String> {
    app.execute_with_zone(
        parse_command(line).unwrap(),
        "",
        at(now),
        chrono_tz::Tz::UTC,
    )
    .unwrap()
    .lines
}

#[test]
fn timer_shown_by_windows_while_closed_does_not_ring_again() {
    let dir = TestDir::new("closed-timer");
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    run(&mut app, "timer start 5m tea", START);
    let scheduled = &app.notifier().backend().scheduled["daily-clock"];
    assert_eq!(scheduled.len(), 1);
    assert_eq!(scheduled[0].at_unix_ms, START + 300_000 + GRACE_MS);
    drop(app);

    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    let lines = app.tick_clock(at(START + 600_000)).unwrap();
    assert_eq!(lines, ["timer 1 went off while Clock was closed: tea"]);
    assert!(app.notifier().backend().shown.is_empty());
    assert_eq!(app.clock().timers()[0].status, TimerStatus::Completed);
}

#[test]
fn open_app_notifies_and_takes_back_the_scheduled_copy() {
    let dir = TestDir::new("open-timer");
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    run(&mut app, "timer start 5m tea", START);
    app.tick_clock(at(START + 300_500)).unwrap();
    assert_eq!(app.notifier().backend().shown.len(), 1);
    assert!(app.notifier().backend().scheduled["daily-clock"].is_empty());
}

#[test]
fn cancel_and_pause_remove_the_scheduled_copy() {
    let dir = TestDir::new("cancel-timer");
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    run(&mut app, "timer start 5m tea", START);
    run(&mut app, "timer pause 1", START + 1_000);
    assert!(app.notifier().backend().scheduled["daily-clock"].is_empty());
    run(&mut app, "timer resume 1", START + 2_000);
    assert_eq!(app.notifier().backend().scheduled["daily-clock"].len(), 1);
    run(&mut app, "timer cancel 1", START + 3_000);
    assert!(app.notifier().backend().scheduled["daily-clock"].is_empty());
}

#[test]
fn failed_hand_off_keeps_the_old_late_notification() {
    let dir = TestDir::new("no-schedule");
    let backend = FakeBackend {
        fail_next: Some("off".into()),
        ..FakeBackend::default()
    };
    let mut app = Daily::load(config(dir.path()), notifier_with_backend(backend)).unwrap();
    let lines = run(&mut app, "timer start 5m tea", START);
    assert!(lines[1].contains("only work while this window is open"));
    drop(app);
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    app.tick_clock(at(START + 600_000)).unwrap();
    assert_eq!(app.notifier().backend().shown.len(), 1);
}

#[test]
fn repeating_alarm_schedules_a_month_ahead() {
    let dir = TestDir::new("repeat");
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    run(
        &mut app,
        "alarm repeat 07:30 Mon,Tue,Wed,Thu,Fri,Sat,Sun UTC up",
        START,
    );
    let count = app.notifier().backend().scheduled["daily-clock"].len();
    assert!((29..=31).contains(&count), "{count}");
}

#[test]
fn calendar_reminder_is_handed_off_and_settled() {
    let dir = TestDir::new("calendar");
    let utc = chrono_tz::Tz::UTC;
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    // START is 2027-01-15T08:00:00Z.
    run(
        &mut app,
        "event add 2027-01-15T10:00 2027-01-15T11:00 UTC Dentist",
        START,
    );
    let uid = app.calendar().events()[0].uid.clone();
    run(&mut app, &format!("event reminder {uid} 15"), START);
    let due = START + 105 * 60_000;
    assert_eq!(
        app.notifier().backend().scheduled["daily-calendar"][0].at_unix_ms,
        due + GRACE_MS
    );
    drop(app);
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    let lines = app.tick_calendar(at(due + 60_000), utc).unwrap();
    assert_eq!(
        lines,
        ["event reminder came while Calendar was closed: Dentist"]
    );
    assert!(app.notifier().backend().shown.is_empty());
}
