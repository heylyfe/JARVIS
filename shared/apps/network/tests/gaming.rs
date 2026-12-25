use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;
use std::time::Duration;

use network_diagnostics::{
    FakeClock, FakePingProbe, GamingHealthSource, GamingHealthState, GamingPingConfig,
    GamingPingMonitor, MonitorError, ProbeError, ProbeOutcome, ProbeReport, ProbeSample,
    ProbeTarget, PublicDnsProvider, RollingLatencyWindow, GAMING_PAYLOAD_LENGTH,
};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn reply(value: u64) -> ProbeOutcome {
    ProbeOutcome::Reply(ms(value))
}

fn target() -> ProbeTarget {
    ProbeTarget::Ip(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)))
}

fn monitor_with(
    outcomes: impl IntoIterator<Item = ProbeOutcome>,
) -> (GamingPingMonitor, FakePingProbe, FakeClock) {
    let probe = FakePingProbe::new(outcomes);
    let clock = FakeClock::default();
    let monitor = GamingPingMonitor::new(
        GamingPingConfig::default(),
        target(),
        probe.clone(),
        clock.clone(),
    )
    .unwrap();
    (monitor, probe, clock)
}

fn fill(
    monitor: &mut GamingPingMonitor,
    clock: &FakeClock,
    count: usize,
) -> network_diagnostics::GamingHealthSnapshot {
    let mut latest = None;
    for index in 0..count {
        if index != 0 {
            clock.advance(Duration::from_secs(2));
        }
        latest = monitor.poll().unwrap();
        assert!(latest.is_some());
    }
    latest.unwrap()
}

fn alternating_replies(count: usize, first: u64, second: u64) -> Vec<ProbeOutcome> {
    (0..count)
        .map(|index| {
            if index % 2 == 0 {
                reply(first)
            } else {
                reply(second)
            }
        })
        .collect()
}

#[test]
fn construction_is_inert_and_rejects_unsafe_targets_and_configs() {
    let probe = FakePingProbe::default();
    let monitor = GamingPingMonitor::new(
        GamingPingConfig::default(),
        target(),
        probe.clone(),
        FakeClock::default(),
    )
    .unwrap();
    assert_eq!(probe.call_count(), 0);
    assert_eq!(monitor.snapshot().state, None);
    assert!(!monitor.snapshot().fresh);

    for invalid in [
        ProbeTarget::hostname(""),
        ProbeTarget::hostname("bad\0name"),
        ProbeTarget::hostname("a".repeat(254)),
        ProbeTarget::gateway(""),
        ProbeTarget::Ip(IpAddr::V6(Ipv6Addr::LOCALHOST)),
    ] {
        assert!(GamingPingMonitor::new(
            GamingPingConfig::default(),
            invalid,
            FakePingProbe::default(),
            FakeClock::default(),
        )
        .is_err());
    }

    for invalid in [
        GamingPingConfig {
            interval: Duration::from_secs(1),
            ..GamingPingConfig::default()
        },
        GamingPingConfig {
            interval: Duration::from_secs(61),
            ..GamingPingConfig::default()
        },
        GamingPingConfig {
            timeout: Duration::ZERO,
            ..GamingPingConfig::default()
        },
        GamingPingConfig {
            timeout: Duration::from_secs(6),
            ..GamingPingConfig::default()
        },
        GamingPingConfig {
            capacity: 9,
            ..GamingPingConfig::default()
        },
        GamingPingConfig {
            window: Duration::from_secs(19),
            stale_after: Duration::from_secs(4),
            ..GamingPingConfig::default()
        },
        GamingPingConfig {
            stale_after: Duration::from_secs(3),
            ..GamingPingConfig::default()
        },
        GamingPingConfig {
            stale_after: Duration::from_secs(301),
            ..GamingPingConfig::default()
        },
    ] {
        assert!(matches!(
            GamingPingMonitor::new(
                invalid,
                target(),
                FakePingProbe::default(),
                FakeClock::default(),
            ),
            Err(MonitorError::Config(_))
        ));
    }
    assert_eq!(probe.call_count(), 0);
}

#[test]
fn poll_enforces_rate_timeout_payload_and_explicit_target() {
    let (mut monitor, probe, clock) = monitor_with(vec![reply(20), reply(21), reply(22)]);

    let first = monitor.poll().unwrap().unwrap();
    assert!(monitor.poll().unwrap().is_none());
    clock.advance(Duration::from_millis(1999));
    assert!(monitor.poll().unwrap().is_none());
    clock.advance(Duration::from_millis(1));
    let second = monitor.poll().unwrap().unwrap();
    clock.advance(Duration::from_secs(2));
    let third = monitor.poll().unwrap().unwrap();

    assert_eq!(
        second.observed_at - first.observed_at,
        Duration::from_secs(2)
    );
    assert_eq!(
        third.observed_at - second.observed_at,
        Duration::from_secs(2)
    );
    let requests = probe.requests();
    assert_eq!(requests.len(), 3);
    for request in requests {
        assert_eq!(request.target, target());
        assert_eq!(request.timeout, Duration::from_secs(1));
        assert_eq!(request.payload, vec![0; GAMING_PAYLOAD_LENGTH]);
    }
}

#[test]
fn rolling_window_enforces_capacity_age_and_monotonic_time() {
    assert!(RollingLatencyWindow::new(usize::MAX, Duration::from_secs(10)).is_err());
    let mut window = RollingLatencyWindow::new(2, Duration::from_secs(10)).unwrap();
    window
        .push(ProbeSample::new(Duration::ZERO, reply(10)))
        .unwrap();
    window
        .push(ProbeSample::new(
            Duration::from_secs(5),
            ProbeOutcome::Timeout,
        ))
        .unwrap();
    window
        .push(ProbeSample::new(
            Duration::from_secs(10),
            ProbeOutcome::Error,
        ))
        .unwrap();
    assert_eq!(window.len(), 2);
    assert_eq!(window.series().stats().timeouts, 1);
    assert_eq!(window.series().stats().errors, 1);

    window
        .push(ProbeSample::new(Duration::from_secs(11), reply(15)))
        .unwrap();
    window
        .push(ProbeSample::new(Duration::from_secs(21), reply(20)))
        .unwrap();
    let samples = window.series();
    assert_eq!(samples.samples().len(), 2);
    assert_eq!(samples.samples()[0].elapsed, Duration::from_secs(11));
    assert_eq!(samples.samples()[1].elapsed, Duration::from_secs(21));
    assert!(window.series_at(Duration::from_secs(20)).is_err());
    assert_eq!(
        window
            .series_at(Duration::from_secs(22))
            .unwrap()
            .samples()
            .len(),
        1
    );
}

#[test]
fn existing_latency_model_computes_jitter_without_mixing_errors_into_loss() {
    let (mut monitor, _, clock) = monitor_with(vec![
        reply(10),
        ProbeOutcome::Timeout,
        ProbeOutcome::Error,
        reply(30),
        reply(20),
    ]);
    let snapshot = fill(&mut monitor, &clock, 5);

    assert_eq!(snapshot.replies, 3);
    assert_eq!(snapshot.timeouts, 1);
    assert_eq!(snapshot.errors, 1);
    assert_eq!(snapshot.jitter, Some(ms(15)));
    assert_eq!(snapshot.timeout_ratio, Some(0.25));
    assert_eq!(snapshot.error_ratio, Some(0.2));
    assert_eq!(snapshot.state, None);
    assert!(snapshot.reason.contains("4/10"));
}

#[test]
fn good_unstable_and_bad_states_have_specific_reasons() {
    let (mut good, _, good_clock) = monitor_with(alternating_replies(10, 20, 22));
    let good = fill(&mut good, &good_clock, 10);
    assert_eq!(good.state, Some(GamingHealthState::Good));
    assert_eq!(good.jitter, Some(ms(2)));
    assert!(good.reason.contains("below warning thresholds"));

    let (mut unstable, _, unstable_clock) = monitor_with(alternating_replies(10, 20, 60));
    let unstable = fill(&mut unstable, &unstable_clock, 10);
    assert_eq!(unstable.state, Some(GamingHealthState::Unstable));
    assert!(unstable.reason.contains("jitter 40.0 ms"));

    let mut bad_outcomes = vec![reply(20); 9];
    bad_outcomes.push(ProbeOutcome::Timeout);
    let (mut bad, _, bad_clock) = monitor_with(bad_outcomes);
    let bad = fill(&mut bad, &bad_clock, 10);
    assert_eq!(bad.state, Some(GamingHealthState::Bad));
    assert!(bad.reason.contains("timed out"));
    assert!(bad.reason.contains("not a proven cause"));
}

#[test]
fn bad_latency_and_jitter_take_priority_over_unstable() {
    let (mut latency, _, latency_clock) = monitor_with(vec![reply(160); 10]);
    let latency = fill(&mut latency, &latency_clock, 10);
    assert_eq!(latency.state, Some(GamingHealthState::Bad));
    assert!(latency.reason.contains("p95 RTT 160.0 ms"));

    let (mut jitter, _, jitter_clock) = monitor_with(alternating_replies(10, 20, 80));
    let jitter = fill(&mut jitter, &jitter_clock, 10);
    assert_eq!(jitter.state, Some(GamingHealthState::Bad));
    assert!(jitter.reason.contains("jitter 60.0 ms"));
}

#[test]
fn insufficient_stale_and_regressing_data_never_becomes_good() {
    let (mut monitor, _, clock) = monitor_with(vec![reply(20); 10]);
    let baseline = fill(&mut monitor, &clock, 9);
    assert_eq!(baseline.state, None);
    assert!(baseline.fresh);
    assert!(baseline.reason.contains("9/10"));

    clock.advance(Duration::from_secs(2));
    fill(&mut monitor, &clock, 1);
    clock.advance(Duration::from_secs(11));
    let stale = monitor.snapshot();
    assert_eq!(stale.state, None);
    assert!(!stale.fresh);
    assert!(stale.reason.contains("stale"));

    clock.set(Duration::ZERO);
    let regressed = monitor.snapshot();
    assert_eq!(regressed.state, None);
    assert!(!regressed.fresh);
    assert!(regressed.reason.contains("clock moved backwards"));
}

#[test]
fn errors_are_visible_separate_and_not_counted_as_timeouts() {
    let probe = FakePingProbe::new(vec![reply(20); 10]);
    probe.push_error(ProbeError::new(
        "FakeResolution",
        Some(11001),
        "synthetic error",
    ));
    let clock = FakeClock::default();
    let mut monitor =
        GamingPingMonitor::new(GamingPingConfig::default(), target(), probe, clock.clone())
            .unwrap();
    let snapshot = fill(&mut monitor, &clock, 11);

    assert_eq!(snapshot.timeouts, 0);
    assert_eq!(snapshot.timeout_ratio, Some(0.0));
    assert_eq!(snapshot.errors, 1);
    assert_eq!(snapshot.error_ratio, Some(1.0 / 11.0));
    assert_eq!(snapshot.state, Some(GamingHealthState::Unstable));
    assert!(snapshot.reason.contains("errors are not counted as loss"));
    assert!(snapshot.last_error.unwrap().contains("11001"));
}

#[test]
fn errors_alone_do_not_produce_a_loss_verdict() {
    let (mut monitor, _, clock) = monitor_with(vec![ProbeOutcome::Error; 10]);
    let snapshot = fill(&mut monitor, &clock, 10);

    assert_eq!(snapshot.state, None);
    assert_eq!(snapshot.errors, 10);
    assert_eq!(snapshot.timeouts, 0);
    assert_eq!(snapshot.timeout_ratio, None);
}

#[test]
fn exact_timeout_and_error_thresholds_are_tested() {
    let mut bad_outcomes = vec![reply(20); 19];
    bad_outcomes.push(ProbeOutcome::Timeout);
    let (mut bad, _, bad_clock) = monitor_with(bad_outcomes);
    assert_eq!(
        fill(&mut bad, &bad_clock, 20).state,
        Some(GamingHealthState::Bad)
    );

    let mut unstable_outcomes = vec![reply(20); 99];
    unstable_outcomes.push(ProbeOutcome::Timeout);
    let (mut unstable, _, unstable_clock) = monitor_with(unstable_outcomes);
    assert_eq!(
        fill(&mut unstable, &unstable_clock, 100).state,
        Some(GamingHealthState::Unstable)
    );

    let probe = FakePingProbe::new(vec![reply(20); 19]);
    probe.push_error(ProbeError::new("fake", None, "synthetic"));
    let clock = FakeClock::default();
    let mut errors =
        GamingPingMonitor::new(GamingPingConfig::default(), target(), probe, clock.clone())
            .unwrap();
    assert_eq!(
        fill(&mut errors, &clock, 20).state,
        Some(GamingHealthState::Unstable)
    );
}

#[test]
fn read_only_source_and_resolved_target_do_not_trigger_probes() {
    let probe = FakePingProbe::default();
    probe.push_report(ProbeReport::new(
        reply(20),
        Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 55))),
    ));
    for _ in 0..9 {
        probe.push_report(ProbeReport::new(
            reply(20),
            Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 55))),
        ));
    }
    let clock = FakeClock::default();
    let mut monitor = GamingPingMonitor::new(
        GamingPingConfig::default(),
        ProbeTarget::public_dns(PublicDnsProvider::Cloudflare),
        probe.clone(),
        clock.clone(),
    )
    .unwrap();
    fill(&mut monitor, &clock, 10);
    let shared = Mutex::new(monitor);
    let source: &dyn GamingHealthSource = &shared;

    let snapshot = source.read_gaming_health();
    assert_eq!(snapshot.state, Some(GamingHealthState::Good));
    assert_eq!(
        snapshot.resolved_target,
        Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 55)))
    );
    assert_eq!(probe.call_count(), 10);
}
