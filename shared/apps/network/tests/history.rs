use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use network_diagnostics::{
    format_rfc3339_utc, parse_rfc3339_utc, GamingHealthSnapshot, GamingHealthState, HealthHistory,
    HealthHistoryEntry, HistoryErrorKind, HistoryLimits, ProbeOutcome, ProbeTarget,
    ABSOLUTE_HISTORY_MAX_BYTES, HISTORY_RETENTION, MONITOR_LINE_MAX_CHARS,
};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "network-history-lib-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn snapshot(state: Option<GamingHealthState>, sequence: u64) -> GamingHealthSnapshot {
    let (replies, timeouts, fresh, reason) = match state {
        Some(GamingHealthState::Good) => (10, 0, true, "good synthetic evidence"),
        Some(GamingHealthState::Unstable) => (10, 0, true, "unstable synthetic evidence"),
        Some(GamingHealthState::Bad) => (9, 1, true, "bad synthetic evidence; cause unknown"),
        None => (0, 0, false, "stale synthetic evidence"),
    };
    let samples = replies + timeouts;
    let address = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10));
    GamingHealthSnapshot {
        sequence,
        observed_at: Duration::from_secs(sequence * 2),
        target: ProbeTarget::hostname("game.example"),
        resolved_target: Some(address),
        state,
        reason: reason.to_string(),
        fresh,
        samples,
        replies,
        timeouts,
        errors: 0,
        mean_rtt: (samples != 0).then(|| Duration::from_millis(20)),
        p95_rtt: (samples != 0).then(|| {
            Duration::from_millis(if state == Some(GamingHealthState::Unstable) {
                60
            } else if state == Some(GamingHealthState::Good) {
                22
            } else {
                20
            })
        }),
        jitter: (samples != 0).then(|| {
            Duration::from_millis(match state {
                Some(GamingHealthState::Good) => 2,
                Some(GamingHealthState::Unstable) => 40,
                _ => 0,
            })
        }),
        timeout_ratio: (samples != 0).then(|| timeouts as f64 / samples as f64),
        error_ratio: (samples != 0).then_some(0.0),
        last_outcome: match state {
            Some(GamingHealthState::Bad) => Some(ProbeOutcome::Timeout),
            None => None,
            _ => Some(ProbeOutcome::Reply(Duration::from_millis(20))),
        },
        last_error: None,
    }
}

fn entry_at(timestamp: i64, state: Option<GamingHealthState>, sequence: u64) -> HealthHistoryEntry {
    HealthHistoryEntry::from_snapshot(&snapshot(state, sequence), timestamp)
}

fn limits(retention: u64, max_bytes: u64, lookback: u64) -> HistoryLimits {
    HistoryLimits {
        retention: Duration::from_secs(retention),
        max_bytes,
        query_lookback: Duration::from_secs(lookback),
    }
}

#[test]
fn monitor_lines_cover_every_state_and_are_single_line_and_capped() {
    for state in [
        GamingHealthState::Good,
        GamingHealthState::Unstable,
        GamingHealthState::Bad,
    ] {
        let line = snapshot(Some(state), 1).monitor_line();
        assert!(line.starts_with(state.monitor_explanation()));
        assert!(line.contains("synthetic evidence"));
        assert!(!line.contains('\n'));
    }
    assert!(snapshot(None, 1)
        .monitor_line()
        .starts_with("Unknown: there is not enough fresh evidence"));

    let mut hostile = snapshot(Some(GamingHealthState::Bad), 1);
    hostile.reason = format!("first\nsecond\tthird\u{0}{}", "x".repeat(1000));
    let line = hostile.monitor_line();
    assert!(line.chars().count() <= MONITOR_LINE_MAX_CHARS);
    assert!(!line.chars().any(|character| character.is_control()));
    assert!(!line.contains("  "));
}

#[test]
fn rfc3339_utc_round_trips_leap_dates_and_rejects_invalid_inputs() {
    for valid in [
        "1970-01-01T00:00:00Z",
        "1970-01-01T00:00:01Z",
        "2000-02-29T12:34:56Z",
        "2024-02-29T23:59:59Z",
        "2026-01-01T00:00:00Z",
        "9999-12-31T23:59:59Z",
    ] {
        let timestamp = parse_rfc3339_utc(valid).unwrap();
        assert_eq!(format_rfc3339_utc(timestamp).unwrap(), valid);
    }
    assert_eq!(parse_rfc3339_utc("1970-01-01T00:00:00Z").unwrap(), 0);

    for invalid in [
        "1969-12-31T23:59:59Z",
        "1900-02-29T00:00:00Z",
        "2023-02-29T00:00:00Z",
        "2024-13-01T00:00:00Z",
        "2024-01-01T24:00:00Z",
        "2024-01-01T00:60:00Z",
        "2024-01-01T00:00:60Z",
        "2024-01-01T00:00:00+00:00",
        "2024-01-01T00:00:00.000Z",
        "not-a-time",
    ] {
        assert!(parse_rfc3339_utc(invalid).is_err(), "accepted {invalid}");
    }
    assert!(format_rfc3339_utc(-1).is_err());
}

#[test]
fn history_is_opt_in_and_round_trips_snapshot_fields() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    let mut history = HealthHistory::create_new(&path, HistoryLimits::default()).unwrap();
    assert!(!path.exists());

    let mut snapshot = snapshot(Some(GamingHealthState::Bad), 7);
    snapshot.target = ProbeTarget::hostname("game.example\n101");
    snapshot.last_error = Some("synthetic\terror\ntext".to_string());
    let expected = HealthHistoryEntry::from_snapshot(&snapshot, 1_767_225_720);
    let appended = history.append_snapshot(&snapshot, 1_767_225_720).unwrap();
    assert_eq!(appended.retained, 1);
    assert_eq!(appended.bytes, fs::metadata(&path).unwrap().len());
    assert!(path.exists());

    let loaded = HealthHistory::load(&path, HistoryLimits::default()).unwrap();
    assert_eq!(loaded.entries(), &[expected]);
    let contents = fs::read_to_string(&path).unwrap();
    assert!(contents.contains("%0A"));
    assert!(contents.contains("%09"));
    assert!(HealthHistory::create_new(&path, HistoryLimits::default()).is_err());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn query_selects_latest_prior_snapshot_and_unknown_outside_lookback() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    let mut history = HealthHistory::create_new(&path, limits(604_800, 8_192, 30)).unwrap();
    history
        .append_entry(entry_at(1000, Some(GamingHealthState::Good), 1))
        .unwrap();
    history
        .append_entry(entry_at(1060, Some(GamingHealthState::Unstable), 2))
        .unwrap();
    history
        .append_entry(entry_at(1120, Some(GamingHealthState::Bad), 3))
        .unwrap();

    let unstable = history.summary_at(1080).unwrap();
    assert_eq!(unstable.selected.unwrap().sequence, 2);
    assert!(unstable.line.contains("connection health was unstable"));
    assert!(unstable.evidence.contains("sequence=2"));

    let boundary = history.summary_at(1090).unwrap();
    assert_eq!(boundary.selected.unwrap().sequence, 2);
    assert!(history.summary_at(1091).unwrap().selected.is_none());

    let bad = history.summary_at(1125).unwrap();
    assert_eq!(bad.selected.unwrap().sequence, 3);
    assert!(bad.line.contains("connection health was bad"));
    assert!(history.summary_at(999).unwrap().selected.is_none());
    let unknown = history.summary_at(2000).unwrap();
    assert!(unknown.selected.is_none());
    assert!(unknown.line.contains("connection health was unknown"));
    assert!(unknown.line.contains("30 seconds"));
}

#[test]
fn retention_prunes_old_entries_and_reloads_the_same_history() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    let mut history = HealthHistory::create_new(&path, limits(100, 8_192, 10)).unwrap();
    history
        .append_entry(entry_at(0, Some(GamingHealthState::Good), 1))
        .unwrap();
    history
        .append_entry(entry_at(50, Some(GamingHealthState::Unstable), 2))
        .unwrap();
    history
        .append_entry(entry_at(100, Some(GamingHealthState::Bad), 3))
        .unwrap();
    let appended = history
        .append_entry(entry_at(101, Some(GamingHealthState::Good), 4))
        .unwrap();
    assert_eq!(appended.removed, 1);
    assert!(appended.rewritten);
    assert_eq!(
        history
            .entries()
            .iter()
            .map(|entry| entry.recorded_at_unix_seconds)
            .collect::<Vec<_>>(),
        [50, 100, 101]
    );

    let loaded = HealthHistory::load(&path, limits(100, 8_192, 10)).unwrap();
    assert_eq!(loaded.entries(), history.entries());
    let appended = history
        .append_entry(entry_at(1000, Some(GamingHealthState::Good), 5))
        .unwrap();
    assert_eq!(appended.removed, 3);
    assert_eq!(appended.retained, 1);
    assert_eq!(HISTORY_RETENTION, Duration::from_secs(7 * 86_400));
}

#[test]
fn byte_cap_prunes_oldest_and_never_exceeds_the_file_limit() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    let mut history = HealthHistory::create_new(&path, limits(604_800, 2048, 300)).unwrap();
    for index in 0..30 {
        let mut entry = entry_at(1000 + index, Some(GamingHealthState::Bad), index as u64 + 1);
        entry.reason = "x".repeat(300);
        let appended = history.append_entry(entry).unwrap();
        let file_bytes = fs::metadata(&path).unwrap().len();
        assert!(file_bytes <= 2048);
        assert_eq!(appended.bytes, file_bytes);
    }
    assert!(!history.entries().is_empty());
    assert!(history.entries().len() < 30);
    assert!(history.entries()[0].recorded_at_unix_seconds > 1000);
    let loaded = HealthHistory::load(&path, limits(604_800, 2048, 300)).unwrap();
    assert_eq!(loaded.entries(), history.entries());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);

    let before = fs::metadata(&path).unwrap().len();
    let mut oversized = entry_at(2000, Some(GamingHealthState::Bad), 100);
    oversized.reason = "x".repeat(10_000);
    assert_eq!(
        history.append_entry(oversized).unwrap_err().kind,
        HistoryErrorKind::EntryTooLarge
    );
    assert_eq!(fs::metadata(&path).unwrap().len(), before);
}

#[test]
fn nonmonotonic_missing_and_corrupt_files_fail_closed() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    let mut history = HealthHistory::create_new(&path, HistoryLimits::default()).unwrap();
    history
        .append_entry(entry_at(1000, Some(GamingHealthState::Good), 1))
        .unwrap();
    let before = fs::read(&path).unwrap();
    assert_eq!(
        history
            .append_entry(entry_at(999, Some(GamingHealthState::Bad), 2))
            .unwrap_err()
            .kind,
        HistoryErrorKind::NonMonotonic
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(history.entries().len(), 1);

    let missing = directory.file("missing.tsv");
    assert!(HealthHistory::load(&missing, HistoryLimits::default()).is_err());
    assert!(!missing.exists());

    fs::write(&path, "not a history file").unwrap();
    assert_eq!(
        HealthHistory::load(&path, HistoryLimits::default())
            .unwrap_err()
            .kind,
        HistoryErrorKind::Format
    );

    fs::write(&path, &before).unwrap();
    let corrupted = String::from_utf8(before.clone())
        .unwrap()
        .replacen("1000\t", "bad\t", 1);
    fs::write(&path, corrupted).unwrap();
    assert!(HealthHistory::load(&path, HistoryLimits::default()).is_err());

    let without_newline = String::from_utf8(before).unwrap();
    fs::write(&path, without_newline.strip_suffix('\n').unwrap()).unwrap();
    assert_eq!(
        HealthHistory::load(&path, HistoryLimits::default())
            .unwrap_err()
            .kind,
        HistoryErrorKind::Format
    );
}

#[test]
fn encoding_preserves_tiny_ratios_and_rejects_duration_overflow() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    let mut history = HealthHistory::create_new(&path, HistoryLimits::default()).unwrap();
    let mut tiny = entry_at(1000, Some(GamingHealthState::Good), 1);
    tiny.timeout_ratio = Some(f64::from_bits(1));
    history.append_entry(tiny.clone()).unwrap();
    let loaded = HealthHistory::load(&path, HistoryLimits::default()).unwrap();
    assert_eq!(loaded.entries(), &[tiny]);

    for field in 0..3 {
        let mut oversized = entry_at(1001, Some(GamingHealthState::Good), 2);
        let huge = Duration::from_secs(u64::MAX);
        match field {
            0 => oversized.observed_at = huge,
            1 => oversized.mean_rtt = Some(huge),
            _ => oversized.last_outcome = Some(ProbeOutcome::Reply(huge)),
        }
        let before = fs::read(&path).unwrap();
        assert_eq!(
            history.append_entry(oversized).unwrap_err().kind,
            HistoryErrorKind::Format
        );
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert_eq!(history.entries().len(), 1);
}

#[test]
fn rewrite_never_removes_a_preexisting_temporary_file() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    let config = limits(100, 8192, 10);
    let mut history = HealthHistory::create_new(&path, config).unwrap();
    history
        .append_entry(entry_at(0, Some(GamingHealthState::Good), 1))
        .unwrap();
    history
        .append_entry(entry_at(50, Some(GamingHealthState::Unstable), 2))
        .unwrap();
    let temporary = directory.file(&format!(".history.tsv.{}.1.tmp", std::process::id()));
    fs::write(&temporary, b"someone else's file").unwrap();
    let before = fs::read(&path).unwrap();

    assert!(history
        .append_entry(entry_at(101, Some(GamingHealthState::Bad), 3))
        .is_err());
    assert_eq!(fs::read(&temporary).unwrap(), b"someone else's file");
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(history.entries().is_empty());
    assert!(history.summary_at(101).is_err());

    fs::remove_file(&temporary).unwrap();
    let mut reloaded = HealthHistory::load(&path, config).unwrap();
    reloaded
        .append_entry(entry_at(101, Some(GamingHealthState::Bad), 3))
        .unwrap();
    assert_eq!(reloaded.entries().len(), 2);
}

#[test]
fn write_failure_poisons_the_writer_until_explicit_reload() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    let mut history = HealthHistory::create_new(&path, HistoryLimits::default()).unwrap();
    history
        .append_entry(entry_at(1000, Some(GamingHealthState::Good), 1))
        .unwrap();
    fs::remove_file(&path).unwrap();

    assert_eq!(
        history
            .append_entry(entry_at(1001, Some(GamingHealthState::Bad), 2))
            .unwrap_err()
            .kind,
        HistoryErrorKind::Io
    );
    assert!(history.entries().is_empty());
    assert!(history.summary_at(1001).is_err());
    let error = history
        .append_entry(entry_at(1002, Some(GamingHealthState::Good), 3))
        .unwrap_err();
    assert!(error.to_string().contains("must be reloaded"));
    assert!(HealthHistory::load(&path, HistoryLimits::default()).is_err());
    assert!(!path.exists());
}

#[test]
fn invalid_limits_and_oversized_loader_input_are_rejected() {
    assert!(limits(604_801, 8192, 30).validate().is_err());
    assert!(limits(100, 512, 10).validate().is_err());
    assert!(limits(100, 8192, 0).validate().is_err());
    assert!(limits(100, 8192, 101).validate().is_err());
    assert!(HistoryLimits {
        retention: Duration::from_millis(1500),
        max_bytes: 8192,
        query_lookback: Duration::from_secs(1),
    }
    .validate()
    .is_err());

    let directory = TestDirectory::new();
    let path = directory.file("huge.tsv");
    let file = fs::File::create(&path).unwrap();
    file.set_len(ABSOLUTE_HISTORY_MAX_BYTES + 1).unwrap();
    assert_eq!(
        HealthHistory::load(&path, HistoryLimits::default())
            .unwrap_err()
            .kind,
        HistoryErrorKind::Format
    );
}

#[test]
fn header_only_file_loads_and_accepts_a_later_append() {
    let directory = TestDirectory::new();
    let path = directory.file("history.tsv");
    fs::write(&path, "NETWORK-HEALTH-HISTORY\t1\n").unwrap();
    let mut history = HealthHistory::load(&path, HistoryLimits::default()).unwrap();
    assert!(history.entries().is_empty());
    history
        .append_entry(entry_at(1000, Some(GamingHealthState::Good), 1))
        .unwrap();
    assert_eq!(
        HealthHistory::load(&path, HistoryLimits::default())
            .unwrap()
            .entries()
            .len(),
        1
    );
}
