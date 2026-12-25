mod common;

use common::{at, notifier, notifier_with_backend, TestDir};
use daily_core::clock::{Clock, ClockError, TimerStatus};
use daily_core::time::parse_when;
use notifications_core::{FakeBackend, Outcome, Severity};

const START: u64 = 1_800_000_000_000;

#[test]
fn timer_pause_resume_and_completion_use_absolute_deadlines() {
    let mut clock = Clock::default();
    let mut notifications = notifier();
    let id = clock.start_timer("tea", 5_000, at(START)).unwrap();
    clock.pause_timer(id, at(START + 2_000)).unwrap();
    assert_eq!(clock.timers()[0].remaining(START + 9_000), 3_000);
    clock.resume_timer(id, at(START + 10_000)).unwrap();
    assert_eq!(clock.timers()[0].remaining(START + 11_000), 2_000);
    let report = clock.tick(at(START + 12_500), &mut notifications).unwrap();
    assert!(report.fired.is_empty());
    let report = clock.tick(at(START + 13_000), &mut notifications).unwrap();
    assert_eq!(report.fired.len(), 1);
    assert_eq!(clock.timers()[0].status, TimerStatus::Completed);
    assert_eq!(notifications.backend().shown.len(), 1);
    assert!(clock
        .tick(at(START + 14_000), &mut notifications)
        .unwrap()
        .fired
        .is_empty());
    assert_eq!(notifications.backend().shown.len(), 1);
}

#[test]
fn alarm_survives_restart_and_fires_only_once() {
    let dir = TestDir::new("alarm-restart");
    let path = dir.path().join("clock.json");
    let mut clock = Clock::default();
    let id = clock
        .add_alarm("stretch", START + 5_000, at(START))
        .unwrap();
    clock.save(&path).unwrap();

    let mut restored = Clock::load(&path).unwrap();
    let mut first_notifier = notifier();
    assert!(restored
        .tick(at(START + 4_999), &mut first_notifier)
        .unwrap()
        .fired
        .is_empty());
    let report = restored
        .tick(at(START + 5_000), &mut first_notifier)
        .unwrap();
    assert_eq!(report.fired[0].id, id);
    assert_eq!(first_notifier.backend().shown.len(), 1);
    let notification = &first_notifier.backend().shown[0].1;
    assert_eq!(notification.source.as_str(), "daily");
    assert_eq!(notification.severity, Severity::Critical);
    restored.save(&path).unwrap();

    let mut after_restart = Clock::load(&path).unwrap();
    let mut second_notifier = notifier();
    assert!(after_restart
        .tick(at(START + 60_000), &mut second_notifier)
        .unwrap()
        .fired
        .is_empty());
    assert_eq!(second_notifier.backend().shown.len(), 0);
}

#[test]
fn missed_alarm_and_timer_fire_on_next_launch() {
    let dir = TestDir::new("missed");
    let path = dir.path().join("clock.json");
    let mut clock = Clock::default();
    clock
        .add_alarm("missed alarm", START + 1_000, at(START))
        .unwrap();
    clock.start_timer("missed timer", 2_000, at(START)).unwrap();
    clock.save(&path).unwrap();

    let mut restored = Clock::load(&path).unwrap();
    let mut notifications = notifier();
    let report = restored
        .tick(at(START + 10_000), &mut notifications)
        .unwrap();
    assert_eq!(report.fired.len(), 2);
    assert_eq!(report.fired[0].label, "missed alarm");
    assert_eq!(report.fired[1].label, "missed timer");
    assert_eq!(notifications.backend().shown.len(), 2);
}

#[test]
fn timer_and_stopwatch_state_survive_reload() {
    let dir = TestDir::new("state-reload");
    let path = dir.path().join("clock.json");
    let mut clock = Clock::default();
    let timer = clock.start_timer("persistent", 10_000, at(START)).unwrap();
    clock.pause_timer(timer, at(START + 4_000)).unwrap();
    clock.start_stopwatch(at(START)).unwrap();
    clock.save(&path).unwrap();

    let mut restored = Clock::load(&path).unwrap();
    assert_eq!(restored.timers()[0].remaining(START + 8_000), 6_000);
    assert_eq!(restored.stopwatch().elapsed(START + 8_000), 8_000);
    restored.pause_stopwatch(at(START + 8_000)).unwrap();
    restored.save(&path).unwrap();
    let restored = Clock::load(&path).unwrap();
    assert_eq!(restored.stopwatch().elapsed(START + 20_000), 8_000);
    assert!(!restored.stopwatch().running());
}

#[test]
fn failed_delivery_remains_pending_for_retry() {
    let mut clock = Clock::default();
    clock.add_alarm("retry", START + 1_000, at(START)).unwrap();
    let mut notifications = notifier_with_backend(FakeBackend {
        fail_next: Some("toast failed".into()),
        ..FakeBackend::default()
    });
    let report = clock.tick(at(START + 1_000), &mut notifications).unwrap();
    assert_eq!(report.retry, vec!["retry"]);
    assert!(!clock.alarms()[0].fired);
    let report = clock.tick(at(START + 1_001), &mut notifications).unwrap();
    assert_eq!(report.fired.len(), 1);
    assert!(clock.alarms()[0].fired);
}

#[test]
fn notification_policy_still_applies_to_daily_alarms() {
    let mut clock = Clock::default();
    clock.add_alarm("night", START + 1_000, at(START)).unwrap();
    let mut notifications = notifier();
    let night = daily_core::ClockNow {
        unix_ms: START + 1_000,
        local_minute: 2 * 60,
    };
    let report = clock.tick(night, &mut notifications).unwrap();
    assert_eq!(report.fired.len(), 1);
    assert_eq!(notifications.backend().shown.len(), 1);
    assert!(notifications.backend().shown[0].2);
    assert!(matches!(
        notifications.history().entries().next().unwrap().outcome,
        Outcome::Shown
    ));
}

#[test]
fn invalid_operations_and_corrupt_state_are_rejected() {
    let mut clock = Clock::default();
    assert!(clock.start_timer("bad", 0, at(START)).is_err());
    assert!(clock.add_alarm("past", START, at(START)).is_err());
    assert!(clock.start_timer("", 1_000, at(START)).is_err());
    assert!(clock.pause_stopwatch(at(START)).is_err());

    let mut due = Clock::default();
    let id = due.start_timer("due", 1_000, at(START)).unwrap();
    assert!(due.pause_timer(id, at(START + 1_000)).is_err());
    let mut notifications = notifier();
    assert_eq!(
        due.tick(at(START + 1_000), &mut notifications)
            .unwrap()
            .fired
            .len(),
        1
    );

    let dir = TestDir::new("corrupt");
    let path = dir.path().join("clock.json");
    std::fs::write(&path, b"{not json").unwrap();
    assert!(matches!(Clock::load(&path), Err(ClockError::Format(_))));
    std::fs::write(&path, b"{\"format_version\":99}").unwrap();
    assert!(matches!(Clock::load(&path), Err(ClockError::Format(_))));
}

#[test]
fn datetime_parser_handles_absolute_timestamps_and_rejects_invalid_dates() {
    assert_eq!(parse_when("@123456").unwrap(), 123_456);
    #[cfg(not(windows))]
    {
        assert_eq!(parse_when("1970-01-01T00:00:00").unwrap(), 0);
        assert_eq!(parse_when("2000-02-29T12:30:15").unwrap(), 951_827_415_000);
    }
    assert!(parse_when("1900-02-29T00:00").is_err());
    assert!(parse_when("2026-13-01T00:00").is_err());
    assert!(parse_when("2026-01-01 00:00").is_err());
    assert!(parse_when("2026-01-01T24:00").is_err());
}
