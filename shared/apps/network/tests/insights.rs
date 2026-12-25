use std::time::Duration;

use network_diagnostics::{
    reconcile_closed_window, AttributedUsage, LatencySeries, ProbeOutcome, ProbeSample,
    SeriesError, UsageError, UsageTotals, UsageWindow,
};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn reply(elapsed_seconds: u64, rtt_ms: u64) -> ProbeSample {
    ProbeSample::new(
        Duration::from_secs(elapsed_seconds),
        ProbeOutcome::Reply(ms(rtt_ms)),
    )
}

fn mixed_latency() -> LatencySeries {
    LatencySeries::new(vec![
        reply(0, 10),
        reply(1, 20),
        ProbeSample::new(Duration::from_secs(2), ProbeOutcome::Timeout),
        ProbeSample::new(Duration::from_secs(3), ProbeOutcome::Error),
        reply(4, 30),
        reply(5, 40),
    ])
    .unwrap()
}

fn usage_window() -> UsageWindow {
    UsageWindow {
        start_unix_seconds: 0,
        end_unix_seconds: 3600,
        granularity_seconds: 3600,
        aggregate: UsageTotals::new(1000, 1000),
        attributed: vec![
            AttributedUsage::new("browser", "Browser", UsageTotals::new(600, 200)),
            AttributedUsage::new("browser", "Browser", UsageTotals::new(50, 50)),
            AttributedUsage::new("chat", "Chat", UsageTotals::new(100, 100)),
        ],
    }
}

#[test]
fn latency_stats_exclude_errors_and_compute_mean_jitter_and_p95() {
    let stats = mixed_latency().stats();

    assert_eq!(stats.replies, 4);
    assert_eq!(stats.timeouts, 1);
    assert_eq!(stats.errors, 1);
    assert_eq!(stats.timeout_ratio, Some(0.2));
    assert_eq!(stats.mean_rtt, Some(ms(25)));
    assert_eq!(stats.jitter, Some(ms(10)));
    assert_eq!(stats.p95_rtt, Some(ms(40)));
}

#[test]
fn latency_graph_marks_timeouts_and_errors() {
    let series = mixed_latency();
    assert_eq!(
        series.render(6),
        "latency (peak RTT): ▃▅??▆█\nloss (X=timeout E=error !=mixed): ..XE..\n"
    );

    let capped = series.render(usize::MAX);
    let graph = capped.lines().next().unwrap().split(": ").nth(1).unwrap();
    assert_eq!(graph.chars().count(), 256);
}

#[test]
fn latency_advice_prioritizes_timeout_evidence() {
    let advice = mixed_latency().advice();

    assert!(advice
        .message
        .contains("Possible packet loss or blocked probes"));
    assert!(advice
        .evidence
        .contains("1/5 probes timed out (20.0%), with 1 probe errors excluded"));
}

#[test]
fn latency_advice_distinguishes_high_latency_and_healthy_samples() {
    let high = LatencySeries::new(vec![reply(0, 100), reply(1, 200)])
        .unwrap()
        .advice();
    assert!(high.message.contains("Latency is high"));

    let healthy = LatencySeries::new(vec![reply(0, 10), reply(1, 20)])
        .unwrap()
        .advice();
    assert!(healthy
        .message
        .contains("No targeted latency/timeout issue"));
}

#[test]
fn latency_errors_and_empty_samples_do_not_become_loss() {
    let errors =
        LatencySeries::new(vec![ProbeSample::new(Duration::ZERO, ProbeOutcome::Error)]).unwrap();
    assert_eq!(errors.stats().timeout_ratio, None);
    assert!(errors.advice().message.contains("No latency verdict"));

    let empty = LatencySeries::new(Vec::new()).unwrap();
    assert_eq!(empty.render(10), "latency: no data\nloss: no data\n");
    assert_eq!(empty.render(0), "");
    assert!(empty.advice().message.contains("No latency verdict"));
}

#[test]
fn latency_rejects_nonmonotonic_samples() {
    let result = LatencySeries::new(vec![reply(2, 10), reply(1, 20)]);

    assert_eq!(result.unwrap_err(), SeriesError::NonMonotonicTimestamp);
}

#[test]
fn identical_timestamps_and_mixed_buckets_remain_visible() {
    let simultaneous = LatencySeries::new(vec![
        ProbeSample::new(Duration::ZERO, ProbeOutcome::Reply(ms(10))),
        ProbeSample::new(Duration::ZERO, ProbeOutcome::Reply(ms(20))),
        ProbeSample::new(Duration::ZERO, ProbeOutcome::Reply(ms(30))),
    ])
    .unwrap();
    assert!(simultaneous.render(3).ends_with("...\n"));

    let mixed = LatencySeries::new(vec![
        ProbeSample::new(Duration::ZERO, ProbeOutcome::Reply(ms(10))),
        ProbeSample::new(Duration::ZERO, ProbeOutcome::Error),
        ProbeSample::new(Duration::ZERO, ProbeOutcome::Timeout),
    ])
    .unwrap();
    assert!(mixed.render(1).ends_with("!\n"));

    let reply_and_timeout = LatencySeries::new(vec![
        ProbeSample::new(Duration::ZERO, ProbeOutcome::Reply(ms(10))),
        ProbeSample::new(Duration::ZERO, ProbeOutcome::Timeout),
    ])
    .unwrap();
    assert!(reply_and_timeout.render(1).ends_with("!\n"));
}

#[test]
fn usage_reconciliation_preserves_residual_and_ranks_apps() {
    let usage = reconcile_closed_window(&usage_window(), 3600).unwrap();

    assert_eq!(usage.attributed, UsageTotals::new(750, 350));
    assert_eq!(usage.unattributed, UsageTotals::new(250, 650));
    assert_eq!(usage.applications.len(), 2);
    assert_eq!(usage.applications[0].id, "browser");
    assert_eq!(usage.applications[0].totals, UsageTotals::new(650, 250));
    assert_eq!(usage.applications[1].id, "chat");
    assert!(usage.advice().message.contains("unattributed"));
}

#[test]
fn usage_render_includes_apps_and_unattributed_bytes() {
    let usage = reconcile_closed_window(&usage_window(), 3600).unwrap();

    assert_eq!(
        usage.render(10),
        "Browser [#####-----] 45.0% bytes_sent=650 bytes_received=250\nChat [#---------] 10.0% bytes_sent=100 bytes_received=100\nUnattributed [#####-----] 45.0% bytes_sent=250 bytes_received=650\n"
    );

    let capped = usage.render(usize::MAX);
    let bar = capped
        .lines()
        .next()
        .unwrap()
        .split('[')
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap();
    assert_eq!(bar.chars().count(), 256);
}

#[test]
fn usage_rejects_open_invalid_and_misaligned_windows() {
    let window = usage_window();
    assert_eq!(
        reconcile_closed_window(&window, 3599).unwrap_err(),
        UsageError::OpenWindow
    );

    let mut invalid = usage_window();
    invalid.start_unix_seconds = 3600;
    assert_eq!(
        reconcile_closed_window(&invalid, 3600).unwrap_err(),
        UsageError::InvalidWindow
    );

    let mut misaligned = usage_window();
    misaligned.start_unix_seconds = 1;
    assert_eq!(
        reconcile_closed_window(&misaligned, 3600).unwrap_err(),
        UsageError::MisalignedWindow
    );

    let mut zero_granularity = usage_window();
    zero_granularity.granularity_seconds = 0;
    assert_eq!(
        reconcile_closed_window(&zero_granularity, 3600).unwrap_err(),
        UsageError::InvalidGranularity
    );
}

#[test]
fn usage_rejects_invalid_attribution_and_inconsistent_totals() {
    let mut empty_id = usage_window();
    empty_id.attributed[0].id.clear();
    assert_eq!(
        reconcile_closed_window(&empty_id, 3600).unwrap_err(),
        UsageError::EmptyAttributionId
    );

    let mut conflicting = usage_window();
    conflicting.attributed[1].name = "Different".to_string();
    assert_eq!(
        reconcile_closed_window(&conflicting, 3600).unwrap_err(),
        UsageError::ConflictingAttributionName("browser".to_string())
    );

    let mut excessive = usage_window();
    excessive.aggregate = UsageTotals::default();
    assert_eq!(
        reconcile_closed_window(&excessive, 3600).unwrap_err(),
        UsageError::AttributedExceedsAggregate
    );
}

#[test]
fn usage_rejects_arithmetic_overflow() {
    let mut window = usage_window();
    window.attributed = vec![
        AttributedUsage::new("app", "App", UsageTotals::new(u64::MAX, 0)),
        AttributedUsage::new("app", "App", UsageTotals::new(1, 0)),
    ];

    assert_eq!(
        reconcile_closed_window(&window, 3600).unwrap_err(),
        UsageError::ArithmeticOverflow
    );
}

#[test]
fn usage_advice_covers_dominant_empty_and_balanced_windows() {
    let mut dominant = usage_window();
    dominant.aggregate = UsageTotals::new(1000, 0);
    dominant.attributed = vec![AttributedUsage::new("app", "App", UsageTotals::new(900, 0))];
    assert!(reconcile_closed_window(&dominant, 3600)
        .unwrap()
        .advice()
        .message
        .contains("dominates"));

    let mut empty = usage_window();
    empty.aggregate = UsageTotals::default();
    empty.attributed.clear();
    assert!(reconcile_closed_window(&empty, 3600)
        .unwrap()
        .advice()
        .message
        .contains("No usage was recorded"));

    let mut balanced = usage_window();
    balanced.aggregate = UsageTotals::new(1000, 0);
    balanced.attributed = vec![
        AttributedUsage::new("a", "A", UsageTotals::new(450, 0)),
        AttributedUsage::new("b", "B", UsageTotals::new(450, 0)),
    ];
    assert!(reconcile_closed_window(&balanced, 3600)
        .unwrap()
        .advice()
        .message
        .contains("No single app dominates"));
}
