mod common;

use common::{at, notifier, notifier_with_backend, TestDir};
use daily_core::app::{parse_command, Command};
use daily_core::calendar::resolve_local;
use daily_core::clock::{next_alarm_occurrence, AlarmRepeat, Clock, FOCUS_TIMER_MS};
use notifications_core::FakeBackend;
use std::collections::BTreeSet;

fn repeat(weekdays: &[u8], timezone: &str, minute_of_day: u32) -> AlarmRepeat {
    AlarmRepeat {
        weekdays: weekdays.iter().copied().collect::<BTreeSet<_>>(),
        timezone: timezone.to_owned(),
        minute_of_day,
    }
}

fn local_ms(value: &str, zone: chrono_tz::Tz) -> u64 {
    let naive = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M").unwrap();
    resolve_local(naive, zone).unwrap().timestamp_millis() as u64
}

#[test]
fn focus_preset_and_repeat_command_are_headless() {
    let Some(Command::TimerStart { label, duration_ms }) = parse_command("timer pomodoro").ok()
    else {
        panic!("pomodoro did not parse")
    };
    assert_eq!(label, "Pomodoro focus");
    assert_eq!(duration_ms, FOCUS_TIMER_MS);

    let Some(Command::AlarmRepeat { label, repeat }) =
        parse_command("alarm repeat 07:30 Mon,Wed,Fri America/New_York Stretch").ok()
    else {
        panic!("repeating alarm did not parse")
    };
    assert_eq!(label, "Stretch");
    assert_eq!(repeat.weekdays, BTreeSet::from([0, 2, 4]));
    assert_eq!(repeat.timezone, "America/New_York");
    assert_eq!(repeat.minute_of_day, 7 * 60 + 30);
    assert!(parse_command("alarm repeat 25:00 Mon UTC bad").is_err());
    assert!(parse_command("alarm repeat 07:30 Funday UTC bad").is_err());
}

#[test]
fn repeating_alarm_persists_and_coalesces_missed_occurrences() {
    let zone = chrono_tz::UTC;
    let rule = repeat(&[0, 1, 2, 3, 4, 5, 6], "UTC", 9 * 60);
    let start = local_ms("2026-01-01T08:00", zone);
    let first = local_ms("2026-01-01T09:00", zone);
    let dir = TestDir::new("repeat-restart");
    let path = dir.path().join("clock.json");
    let mut clock = Clock::default();
    let id = clock.add_repeating_alarm("stand", rule, at(start)).unwrap();
    assert_eq!(clock.alarms()[0].at_unix_ms, first);
    clock.save(&path).unwrap();

    let mut restored = Clock::load(&path).unwrap();
    let mut notifications = notifier();
    let report = restored
        .tick(at(local_ms("2026-01-03T10:00", zone)), &mut notifications)
        .unwrap();
    assert_eq!(report.fired.len(), 1);
    assert_eq!(report.fired[0].id, id);
    assert_eq!(notifications.backend().shown.len(), 1);
    assert_eq!(
        restored.alarms()[0].at_unix_ms,
        local_ms("2026-01-04T09:00", zone)
    );
    assert!(!restored.alarms()[0].fired);
    assert!(notifications.backend().shown[0]
        .1
        .effective_dedup_key()
        .contains(&first.to_string()));
    restored.save(&path).unwrap();

    let mut after_restart = Clock::load(&path).unwrap();
    let mut next_notifications = notifier();
    assert!(after_restart
        .tick(
            at(local_ms("2026-01-04T08:59", zone)),
            &mut next_notifications
        )
        .unwrap()
        .fired
        .is_empty());
    assert_eq!(
        after_restart
            .tick(
                at(local_ms("2026-01-04T09:00", zone)),
                &mut next_notifications
            )
            .unwrap()
            .fired
            .len(),
        1
    );
}

#[test]
fn failed_repeat_delivery_retries_the_same_occurrence() {
    let zone = chrono_tz::UTC;
    let start = local_ms("2026-01-01T08:00", zone);
    let first = local_ms("2026-01-01T09:00", zone);
    let mut clock = Clock::default();
    clock
        .add_repeating_alarm(
            "retry",
            repeat(&[0, 1, 2, 3, 4, 5, 6], "UTC", 9 * 60),
            at(start),
        )
        .unwrap();
    let mut notifications = notifier_with_backend(FakeBackend {
        fail_next: Some("toast failed".into()),
        ..FakeBackend::default()
    });
    let report = clock.tick(at(first), &mut notifications).unwrap();
    assert_eq!(report.retry, vec!["retry"]);
    assert_eq!(clock.alarms()[0].at_unix_ms, first);
    let report = clock.tick(at(first + 1), &mut notifications).unwrap();
    assert_eq!(report.fired.len(), 1);
    assert_eq!(
        clock.alarms()[0].at_unix_ms,
        local_ms("2026-01-02T09:00", zone)
    );
}

#[test]
fn spring_forward_gap_skips_to_the_next_selected_weekday() {
    let zone = chrono_tz::America::New_York;
    let rule = repeat(&[6], "America/New_York", 2 * 60 + 30);
    let after = local_ms("2026-03-07T12:00", chrono_tz::UTC);
    assert_eq!(
        next_alarm_occurrence(&rule, after).unwrap(),
        local_ms("2026-03-15T02:30", zone)
    );
}

#[test]
fn fall_back_uses_the_earlier_instant() {
    let zone = chrono_tz::America::New_York;
    let rule = repeat(&[6], "America/New_York", 60 + 30);
    let after = local_ms("2026-10-31T12:00", chrono_tz::UTC);
    let expected = resolve_local(
        chrono::NaiveDateTime::parse_from_str("2026-11-01T01:30", "%Y-%m-%dT%H:%M").unwrap(),
        zone,
    )
    .unwrap();
    assert_eq!(
        next_alarm_occurrence(&rule, after).unwrap(),
        expected.timestamp_millis() as u64
    );
    assert_eq!(
        expected.timestamp_millis() as u64,
        local_ms("2026-11-01T05:30", chrono_tz::UTC)
    );
    assert_ne!(
        expected.timestamp_millis() as u64,
        local_ms("2026-11-01T06:30", chrono_tz::UTC)
    );
}

#[test]
fn invalid_repeats_are_rejected_without_replacing_one_shot_alarms() {
    let mut clock = Clock::default();
    let now = at(1_800_000_000_000);
    assert!(clock
        .add_repeating_alarm("empty", repeat(&[], "UTC", 60), now)
        .is_err());
    assert!(clock
        .add_repeating_alarm("zone", repeat(&[0], "Mars/Olympus", 60), now)
        .is_err());
    assert!(clock
        .add_repeating_alarm("time", repeat(&[0], "UTC", 1440), now)
        .is_err());
    let id = clock.add_alarm("once", now.unix_ms + 1000, now).unwrap();
    assert_eq!(id, 1);
    assert!(clock.alarms()[0].repeat.is_none());
}
