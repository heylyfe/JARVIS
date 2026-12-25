use ::settings::{Registry, SettingValue};
use notifications_core::settings::{
    config_from_values, default_config, source_min_severity_key, NotificationSettingsProvider,
    QUIET_HOURS_ENABLED,
};
use notifications_core::*;
use std::collections::BTreeMap;

const NOON: Now = Now {
    unix_secs: 1_000_000,
    local_minute: 12 * 60,
};

fn at(secs: u64) -> Now {
    Now {
        unix_secs: NOON.unix_secs + secs,
        local_minute: NOON.local_minute,
    }
}

fn src(name: &str) -> Source {
    Source::new(name).unwrap()
}

fn notifier_with(state: PolicyState, presence: SystemPresence) -> Notifier<FakeBackend> {
    Notifier::new(
        default_config(),
        FakeBackend::default(),
        Box::new(FixedActivity(state)),
        Box::new(FixedPresence(presence)),
    )
}

fn notifier() -> Notifier<FakeBackend> {
    notifier_with(PolicyState::Normal, SystemPresence::Available)
}

fn info(title: &str) -> Notification {
    Notification::new(src("automation"), Severity::Info, title)
}

fn critical(title: &str) -> Notification {
    Notification::new(src("sandbox"), Severity::Critical, title)
}

#[test]
fn shows_a_valid_notification_and_logs_it() {
    let mut n = notifier();
    let receipt = n
        .notify(info("Backup finished").body("3 files"), NOON)
        .unwrap();
    assert_eq!(receipt.outcome, Outcome::Shown);
    assert_eq!(n.backend().shown.len(), 1);
    assert!(n.backend().shown[0].2, "popup");
    assert_eq!(n.history().len(), 1);
}

#[test]
fn rejects_approval_actions_and_bad_input() {
    let mut n = notifier();
    for label in ["Approve", "Allow once", "Confirm run", "Grant access"] {
        let bad = info("Run waiting").action(Action::Open {
            label: label.into(),
            route: "runs/1".into(),
        });
        assert!(matches!(
            n.notify(bad, NOON),
            Err(NotificationError::ApprovalAction(_))
        ));
    }
    let sneaky = info("Run waiting").action(Action::Open {
        label: "Open".into(),
        route: "runs/1/approve".into(),
    });
    assert!(n.notify(sneaky, NOON).is_err());
    assert_eq!(
        n.notify(info("  "), NOON),
        Err(NotificationError::EmptyTitle)
    );
    let many = (0..4).fold(info("x"), |n, _| n.action(Action::Dismiss));
    assert_eq!(n.notify(many, NOON), Err(NotificationError::TooManyActions));
    assert!(Source::new("Bad Source").is_err());
    assert!(n.backend().shown.is_empty());
}

#[test]
fn quiet_hours_make_it_silent_but_critical_breaks_through() {
    let mut n = notifier();
    let night = Now {
        unix_secs: NOON.unix_secs,
        local_minute: 2 * 60,
    };
    assert_eq!(
        n.notify(info("Nightly run"), night).unwrap().outcome,
        Outcome::Silent(SilentReason::QuietHours)
    );
    assert!(!n.backend().shown[0].2, "no popup");
    assert_eq!(
        n.notify(critical("Emergency stop"), night).unwrap().outcome,
        Outcome::Shown
    );
}

#[test]
fn quiet_hours_wrap_midnight() {
    let q = QuietHours {
        start_minute: 23 * 60,
        end_minute: 7 * 60,
    };
    assert!(q.contains(23 * 60) && q.contains(0) && q.contains(7 * 60 - 1));
    assert!(!q.contains(7 * 60) && !q.contains(12 * 60));
    let day = QuietHours {
        start_minute: 60,
        end_minute: 120,
    };
    assert!(day.contains(90) && !day.contains(120));
}

#[test]
fn gaming_and_full_screen_are_silent() {
    let mut gaming = notifier_with(PolicyState::Gaming, SystemPresence::Available);
    assert_eq!(
        gaming.notify(info("Update ready"), NOON).unwrap().outcome,
        Outcome::Silent(SilentReason::Gaming)
    );
    assert_eq!(
        gaming
            .notify(critical("Disk failing"), NOON)
            .unwrap()
            .outcome,
        Outcome::Shown
    );

    let mut busy = notifier_with(PolicyState::Normal, SystemPresence::Busy);
    assert_eq!(
        busy.notify(info("Update ready"), NOON).unwrap().outcome,
        Outcome::Silent(SilentReason::FullScreen)
    );

    let mut config = default_config();
    config.critical_breaks_through = false;
    let mut strict = notifier_with(PolicyState::Gaming, SystemPresence::Available);
    strict.set_config(config, NOON);
    assert_eq!(
        strict
            .notify(critical("Disk failing"), NOON)
            .unwrap()
            .outcome,
        Outcome::Silent(SilentReason::Gaming)
    );
}

#[test]
fn away_and_windows_quiet_time_hold_even_critical() {
    let mut away = notifier_with(PolicyState::Normal, SystemPresence::Away);
    assert_eq!(
        away.notify(critical("x"), NOON).unwrap().outcome,
        Outcome::Silent(SilentReason::Away)
    );
    let mut standby = notifier_with(PolicyState::Standby, SystemPresence::Available);
    assert_eq!(
        standby.notify(info("x"), NOON).unwrap().outcome,
        Outcome::Silent(SilentReason::Away)
    );
    let mut first_hour = notifier_with(PolicyState::Normal, SystemPresence::WindowsQuietTime);
    assert_eq!(
        first_hour.notify(critical("x"), NOON).unwrap().outcome,
        Outcome::Silent(SilentReason::WindowsQuietTime)
    );
}

#[test]
fn duplicates_fold_into_one_entry_until_the_window_ends() {
    let mut n = notifier();
    let first = n.notify(info("Ping lost"), NOON).unwrap();
    let again = n.notify(info("Ping lost"), at(30)).unwrap();
    assert_eq!(again.outcome, Outcome::Dropped(DropReason::Duplicate));
    assert_eq!(again.id, first.id);
    assert_eq!(n.history().len(), 1);
    let entry = n.history().entries().next().unwrap();
    assert_eq!((entry.count, entry.last_seen_at), (2, at(30).unix_secs));
    assert_eq!(n.backend().shown.len(), 1);

    let keyed = info("Ping lost (2)").dedup_key("Ping lost");
    assert_eq!(
        n.notify(keyed, at(60)).unwrap().outcome,
        Outcome::Dropped(DropReason::Duplicate)
    );
    assert_eq!(
        n.notify(info("Ping lost"), at(601)).unwrap().outcome,
        Outcome::Shown
    );
}

#[test]
fn rate_limit_is_per_source_and_spares_critical() {
    let mut n = notifier();
    for i in 0..5 {
        assert_eq!(
            n.notify(info(&format!("run {i}")), at(i)).unwrap().outcome,
            Outcome::Shown
        );
    }
    assert_eq!(
        n.notify(info("run 5"), at(5)).unwrap().outcome,
        Outcome::Dropped(DropReason::RateLimited)
    );
    let other = Notification::new(src("updater"), Severity::Info, "Update ready");
    assert_eq!(n.notify(other, at(5)).unwrap().outcome, Outcome::Shown);
    for i in 0..3 {
        assert_eq!(
            n.notify(critical(&format!("c{i}")), at(5)).unwrap().outcome,
            Outcome::Shown
        );
    }
    assert_eq!(
        n.notify(info("run 6"), at(61)).unwrap().outcome,
        Outcome::Shown
    );
}

#[test]
fn settings_disable_sources_and_filter_severity() {
    let mut n = notifier();
    let network_info = Notification::new(src("network"), Severity::Info, "Ping 20 ms");
    assert_eq!(
        n.notify(network_info, NOON).unwrap().outcome,
        Outcome::Dropped(DropReason::BelowMinSeverity)
    );

    let mut config = default_config();
    config.sources.get_mut("automation").unwrap().enabled = false;
    n.set_config(config.clone(), NOON);
    assert_eq!(
        n.notify(info("x"), NOON).unwrap().outcome,
        Outcome::Dropped(DropReason::SourceDisabled)
    );
    config.enabled = false;
    n.set_config(config, NOON);
    assert_eq!(
        n.notify(critical("x"), NOON).unwrap().outcome,
        Outcome::Dropped(DropReason::AllDisabled)
    );
    // Unknown sources use the default policy.
    n.set_config(default_config(), NOON);
    let unknown = Notification::new(src("workspaces"), Severity::Info, "Layout saved");
    assert_eq!(n.notify(unknown, NOON).unwrap().outcome, Outcome::Shown);
}

#[test]
fn expired_notifications_are_not_shown() {
    let mut n = notifier();
    let stale = info("Old").expires_at(NOON.unix_secs);
    assert_eq!(
        n.notify(stale, NOON).unwrap().outcome,
        Outcome::Dropped(DropReason::Expired)
    );
    let fresh = info("Fresh").expires_at(NOON.unix_secs + 60);
    assert_eq!(n.notify(fresh, NOON).unwrap().outcome, Outcome::Shown);
}

#[test]
fn backend_failure_is_kept_in_history() {
    let mut n = Notifier::new(
        default_config(),
        FakeBackend {
            fail_next: Some("no AUMID".into()),
            ..FakeBackend::default()
        },
        Box::new(FixedActivity(PolicyState::Normal)),
        Box::new(FixedPresence::default()),
    );
    let receipt = n.notify(info("x"), NOON).unwrap();
    assert_eq!(receipt.outcome, Outcome::Failed("no AUMID".into()));
    assert_eq!(n.history().len(), 1);
}

#[test]
fn withdraw_reaches_the_backend() {
    let mut n = notifier();
    let id = n.notify(info("Network down"), NOON).unwrap().id;
    n.withdraw(id).unwrap();
    assert_eq!(n.backend().withdrawn, vec![id]);
    assert!(n.withdraw(999).is_err());
}

#[test]
fn history_is_capped_by_count_and_age() {
    let mut config = default_config();
    config.history_max_entries = 3;
    config.rate_limit_per_minute = 60;
    let mut n = notifier();
    n.set_config(config, NOON);
    for i in 0..5 {
        n.notify(info(&format!("m{i}")), at(i)).unwrap();
    }
    let titles: Vec<_> = n
        .history()
        .entries()
        .map(|e| e.notification.title.as_str())
        .collect();
    assert_eq!(titles, ["m2", "m3", "m4"]);

    let mut history = History::new(100, 60);
    history.push(entry(1, 0));
    history.push(entry(2, 100));
    assert_eq!(history.len(), 1);
}

fn entry(id: u64, at: u64) -> HistoryEntry {
    HistoryEntry {
        id,
        received_at: at,
        last_seen_at: at,
        count: 1,
        notification: info("x"),
        outcome: Outcome::Shown,
    }
}

#[test]
fn history_round_trips_jsonl_and_skips_corrupt_lines() {
    let mut n = notifier();
    n.notify(info("a").body("line \"one\""), NOON).unwrap();
    n.notify(critical("b"), NOON).unwrap();
    let text = n.history().to_jsonl() + "{not json\n";
    let (loaded, skipped) = History::from_jsonl(&text, 500, 86_400, NOON.unix_secs);
    assert_eq!(skipped, 1);
    assert_eq!(loaded.len(), 2);
    let entries: Vec<_> = loaded.entries().cloned().collect();
    assert_eq!(entries, n.history().entries().cloned().collect::<Vec<_>>());

    let mut resumed = notifier().with_history(loaded);
    assert_eq!(resumed.notify(info("c"), NOON).unwrap().id, 3);
}

#[test]
fn settings_provider_fits_the_shared_schema() {
    let mut registry = Registry::new();
    registry
        .register_provider(&NotificationSettingsProvider)
        .unwrap();
    assert!(registry.schema("notifications.enabled").is_some());
    assert!(registry
        .schema("notifications.source.resource_engine.min_severity")
        .is_some());

    let defaults: BTreeMap<String, SettingValue> = registry
        .schemas()
        .map(|s| (s.key().to_owned(), s.default_value().clone()))
        .collect();
    assert_eq!(config_from_values(&defaults).unwrap(), default_config());

    let mut values = BTreeMap::new();
    values.insert(QUIET_HOURS_ENABLED.to_owned(), SettingValue::Bool(false));
    values.insert(
        source_min_severity_key("network"),
        SettingValue::String("critical".into()),
    );
    let config = config_from_values(&values).unwrap();
    assert_eq!(config.quiet_hours, None);
    assert_eq!(config.source("network").min_severity, Severity::Critical);

    values.insert(
        "notifications.rate_limit_per_minute".into(),
        SettingValue::Integer(0),
    );
    assert!(config_from_values(&values).is_err());
}

#[test]
fn toast_xml_is_escaped_and_never_urgent() {
    let n = Notification::new(src("updater"), Severity::Critical, "<Update> & \"go\"")
        .body("a'b")
        .action(Action::Open {
            label: "Details".into(),
            route: "updates/7".into(),
        })
        .action(Action::Dismiss);
    let xml = toast_xml(&Delivery {
        id: 7,
        notification: &n,
        popup: false,
        thumbnail: None,
        silent: false,
    });
    assert!(xml.contains("&lt;Update&gt; &amp; &quot;go&quot;"));
    assert!(xml.contains("a&apos;b"));
    assert!(xml.contains("lyfeos-notify:open?id=7&amp;source=updater&amp;route=updates/7"));
    assert!(xml.contains("activationType=\"system\""));
    assert!(xml.contains("<audio silent=\"true\"/>"));
    assert!(!xml.contains("urgent"));
    assert_eq!(toast_tag(7), "n7");
}

#[test]
fn activation_only_opens_screens() {
    let uri = activation_uri(4, &src("automation"), "runs/4");
    assert_eq!(
        parse_activation(&uri),
        Some(Activation::Open {
            id: 4,
            source: src("automation"),
            route: "runs/4".into()
        })
    );
    for bad in [
        "lyfeos-notify:approve?id=4&source=automation&route=runs/4",
        "lyfeos-notify:open?id=4&source=automation&route=runs/4/approve",
        "lyfeos-notify:open?id=4&source=automation&route=../../x?y",
        "lyfeos-notify:open?id=4&source=automation&route=../settings",
        "lyfeos-notify:open?id=4&source=automation&route=runs/4&grant=1",
        "https://example.com",
    ] {
        assert_eq!(parse_activation(bad), None, "{bad}");
    }
}

#[test]
fn a_rate_limited_notification_is_not_held_back_as_a_duplicate() {
    let mut n = notifier();
    for i in 0..5 {
        n.notify(info(&format!("run {i}")), at(i)).unwrap();
    }
    assert_eq!(
        n.notify(info("disk full"), at(5)).unwrap().outcome,
        Outcome::Dropped(DropReason::RateLimited)
    );
    // The rate window has passed: the same message must now be shown.
    assert_eq!(
        n.notify(info("disk full"), at(70)).unwrap().outcome,
        Outcome::Shown
    );
}

#[test]
fn a_retry_after_backend_failure_is_not_a_duplicate() {
    let mut n = Notifier::new(
        default_config(),
        FakeBackend {
            fail_next: Some("toast service busy".into()),
            ..FakeBackend::default()
        },
        Box::new(FixedActivity(PolicyState::Normal)),
        Box::new(FixedPresence::default()),
    );
    assert!(matches!(
        n.notify(info("x"), NOON).unwrap().outcome,
        Outcome::Failed(_)
    ));
    assert_eq!(n.notify(info("x"), at(1)).unwrap().outcome, Outcome::Shown);
    assert_eq!(n.backend().shown.len(), 1);
}
