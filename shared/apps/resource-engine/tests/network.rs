#![cfg(feature = "network-adapter")]

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use network_diagnostics::{
    FakeClock, FakePingProbe, GamingHealthSource, GamingPingConfig, GamingPingMonitor,
    ProbeOutcome, ProbeTarget,
};
use resource_engine::{
    NetworkHealthAdapter, NetworkHealthState, NetworkSignalSource, NETWORK_ADAPTER_CONTRACT_VERSION,
};

fn shared_monitor(
    outcomes: Vec<ProbeOutcome>,
) -> (Arc<Mutex<GamingPingMonitor>>, FakePingProbe, FakeClock) {
    let outcome_count = outcomes.len();
    let probe = FakePingProbe::new(outcomes);
    let clock = FakeClock::default();
    let mut monitor = GamingPingMonitor::new(
        GamingPingConfig::default(),
        ProbeTarget::Ip(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))),
        probe.clone(),
        clock.clone(),
    )
    .unwrap();
    for index in 0..outcome_count {
        if index != 0 {
            clock.advance(Duration::from_secs(2));
        }
        assert!(monitor.poll().unwrap().is_some());
    }
    (Arc::new(Mutex::new(monitor)), probe, clock)
}

fn replies(count: usize) -> Vec<ProbeOutcome> {
    (0..count)
        .map(|index| {
            ProbeOutcome::Reply(Duration::from_millis(if index % 2 == 0 { 20 } else { 22 }))
        })
        .collect()
}

#[test]
fn adapter_maps_versioned_health_and_never_polls() {
    let (monitor, probe, _) = shared_monitor(replies(10));
    let source: Arc<dyn GamingHealthSource> = monitor;
    let adapter = NetworkHealthAdapter::new(source);

    let signal = adapter.read_network_signal();
    assert_eq!(signal.contract_version, NETWORK_ADAPTER_CONTRACT_VERSION);
    assert_eq!(signal.sequence, 10);
    assert_eq!(signal.observed_at, Duration::from_secs(18));
    assert_eq!(signal.state, Some(NetworkHealthState::Good));
    assert!(signal.fresh);
    assert_eq!(signal.samples, 10);
    assert_eq!(signal.jitter, Some(Duration::from_millis(2)));
    assert_eq!(signal.timeout_ratio, Some(0.0));
    assert_eq!(signal.error_ratio, Some(0.0));
    assert_eq!(signal.target, "192.0.2.10");
    assert!(signal.reason.contains("below warning thresholds"));
    assert!(signal.monitor_line().starts_with("Good:"));
    assert!(signal.monitor_line().contains(&signal.reason));
    assert_eq!(probe.call_count(), 10);

    let _ = adapter.read();
    assert_eq!(probe.call_count(), 10);
}

#[test]
fn adapter_preserves_unknown_and_stale_states() {
    let (monitor, _, clock) = shared_monitor(replies(9));
    let source: Arc<dyn GamingHealthSource> = monitor;
    let adapter = NetworkHealthAdapter::new(source);

    let baseline = adapter.read();
    assert_eq!(baseline.state, None);
    assert!(baseline.fresh);
    assert!(baseline.reason.contains("9/10"));
    assert!(baseline.monitor_line().starts_with("Unknown:"));
    assert!(baseline.monitor_line().contains("9/10"));

    clock.advance(Duration::from_secs(11));
    let stale = adapter.read();
    assert_eq!(stale.state, None);
    assert!(!stale.fresh);
    assert!(stale.reason.contains("stale"));
    assert!(stale.monitor_line().starts_with("Unknown:"));
    assert!(stale.monitor_line().contains("stale"));
}
