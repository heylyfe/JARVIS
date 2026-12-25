use std::net::{IpAddr, Ipv4Addr};

use network_diagnostics::{
    summarize, Adapter, AdapterEvidence, AdapterState, CollectionIssue, Connectivity,
    DiagnosticError, DnsProbe, FakeDiagnostics, Finding, NetworkDiagnostics, Snapshot,
};

fn address(last_octet: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(192, 168, 1, last_octet))
}

fn connected_adapter() -> Adapter {
    let mut adapter = Adapter::new("adapter-1", "Wi-Fi");
    adapter.state = AdapterState::Up;
    adapter.addresses.push(address(10));
    adapter.gateways.push(address(1));
    adapter.dns_servers.push(address(1));
    adapter
}

fn healthy_snapshot() -> Snapshot {
    Snapshot::new(
        vec![connected_adapter()],
        Connectivity::new(Connectivity::IPV4_SUBNET | Connectivity::IPV4_INTERNET),
        DnsProbe::success("example.com"),
    )
}

#[test]
fn fake_returns_ordered_samples_and_errors() {
    let first = healthy_snapshot();
    let mut second = healthy_snapshot();
    second.adapters.clear();
    let error = DiagnosticError::new("test", 42, "expected failure");
    let mut fake =
        FakeDiagnostics::from_results([Ok(first.clone()), Ok(second.clone()), Err(error.clone())]);

    assert_eq!(fake.sample().unwrap(), first);
    assert_eq!(fake.sample().unwrap(), second);
    assert_eq!(fake.sample().unwrap_err(), error);
    assert_eq!(
        fake.sample().unwrap_err().message,
        "no fake sample remains".to_string()
    );
}

#[test]
fn no_adapter_retains_the_observed_count() {
    let mut snapshot = healthy_snapshot();
    snapshot.adapters.clear();

    let summary = summarize(&snapshot);

    assert!(summary
        .findings
        .contains(&Finding::NoAdapter { adapter_count: 0 }));
    assert!(!summary
        .findings
        .iter()
        .any(|finding| matches!(finding, Finding::NoGateway { .. })));
}

#[test]
fn no_gateway_lists_each_connected_adapter_as_evidence() {
    let mut first = connected_adapter();
    first.gateways.clear();
    let mut second = Adapter::new("adapter-2", "Ethernet");
    second.state = AdapterState::Up;
    second.gateways.clear();
    second.dns_servers.push(address(1));
    let mut down = Adapter::new("adapter-3", "Disconnected");
    down.state = AdapterState::Down;
    let snapshot = Snapshot::new(
        vec![first, second, down],
        Connectivity::new(Connectivity::IPV4_SUBNET),
        DnsProbe::success("example.com"),
    );

    let summary = summarize(&snapshot);

    assert!(summary.findings.contains(&Finding::NoGateway {
        adapters: vec![
            AdapterEvidence {
                id: "adapter-1".to_string(),
                name: "Wi-Fi".to_string(),
            },
            AdapterEvidence {
                id: "adapter-2".to_string(),
                name: "Ethernet".to_string(),
            },
        ],
        gateway_count: 0,
    }));
}

#[test]
fn one_gateway_prevents_a_machine_wide_no_gateway_finding() {
    let mut without_gateway = connected_adapter();
    without_gateway.gateways.clear();
    let snapshot = Snapshot::new(
        vec![without_gateway, connected_adapter()],
        Connectivity::new(Connectivity::IPV4_INTERNET),
        DnsProbe::success("example.com"),
    );

    assert!(!summarize(&snapshot)
        .findings
        .iter()
        .any(|finding| matches!(finding, Finding::NoGateway { .. })));
}

#[test]
fn dns_failure_includes_the_query_and_raw_status() {
    let mut snapshot = healthy_snapshot();
    snapshot.dns = DnsProbe::failed("example.com", 9003);

    let summary = summarize(&snapshot);

    assert!(summary.findings.contains(&Finding::DnsFailing {
        query: "example.com".to_string(),
        status: 9003,
    }));
    assert!(!summary
        .findings
        .iter()
        .any(|finding| matches!(finding, Finding::CaptivePortalSuspected { .. })));
}

#[test]
fn missing_dns_configuration_is_distinct_from_query_failure() {
    let mut adapter = connected_adapter();
    adapter.dns_servers.clear();
    let snapshot = Snapshot::new(
        vec![adapter],
        Connectivity::new(Connectivity::IPV4_INTERNET),
        DnsProbe::not_configured(),
    );

    let summary = summarize(&snapshot);

    assert!(summary.findings.contains(&Finding::DnsNotConfigured {
        adapters: vec![AdapterEvidence {
            id: "adapter-1".to_string(),
            name: "Wi-Fi".to_string(),
        }],
    }));
    assert!(!summary
        .findings
        .iter()
        .any(|finding| matches!(finding, Finding::DnsFailing { .. })));
}

#[test]
fn captive_portal_suspicion_retains_all_supporting_evidence() {
    let mut snapshot = healthy_snapshot();
    snapshot.connectivity =
        Connectivity::new(Connectivity::IPV4_SUBNET | Connectivity::IPV4_LOCAL_NETWORK);

    let summary = summarize(&snapshot);

    assert!(summary.findings.contains(&Finding::CaptivePortalSuspected {
        connectivity_flags: Connectivity::IPV4_SUBNET | Connectivity::IPV4_LOCAL_NETWORK,
        gateways: vec![address(1)],
        dns_query: "example.com".to_string(),
    }));
    assert!(summary.headline().contains("also possible"));
}

#[test]
fn captive_portal_suspicion_rejects_contradictory_or_missing_evidence() {
    let internet = healthy_snapshot();
    assert!(!summarize(&internet)
        .findings
        .iter()
        .any(|finding| matches!(finding, Finding::CaptivePortalSuspected { .. })));

    let mut no_gateway = healthy_snapshot();
    no_gateway.connectivity = Connectivity::new(Connectivity::IPV6_SUBNET);
    no_gateway.adapters[0].gateways.clear();
    assert!(!summarize(&no_gateway)
        .findings
        .iter()
        .any(|finding| matches!(finding, Finding::CaptivePortalSuspected { .. })));

    let mut disconnected = healthy_snapshot();
    disconnected.connectivity = Connectivity::default();
    assert!(!summarize(&disconnected)
        .findings
        .iter()
        .any(|finding| matches!(finding, Finding::CaptivePortalSuspected { .. })));
}

#[test]
fn collection_issues_are_counted_without_inventing_a_fault() {
    let mut snapshot = healthy_snapshot();
    snapshot.issues.push(CollectionIssue::new(
        Some("adapter-1".to_string()),
        "PdhGetFormattedCounterValue",
        3221228486,
        "counter data is not available",
    ));

    let summary = summarize(&snapshot);

    assert!(summary.findings.is_empty());
    assert_eq!(summary.issue_count, 1);
    assert!(summary.headline().contains("unavailable"));
    assert_eq!(
        summary.evidence_report(),
        vec!["Collection issues: 1; see Snapshot::issues for operation and status evidence."]
    );
}

#[test]
fn evidence_report_makes_captive_portal_evidence_visible() {
    let mut snapshot = healthy_snapshot();
    snapshot.connectivity =
        Connectivity::new(Connectivity::IPV4_SUBNET | Connectivity::IPV4_LOCAL_NETWORK);

    let summary = summarize(&snapshot);

    assert_eq!(
        summary.evidence_report(),
        vec!["Captive portal suspected, but upstream, routing, firewall, or NLM detection failures are also possible. Evidence: NLM flags: 0x30; gateways: 192.168.1.1; successful DNS query: example.com."]
    );
}

#[test]
fn fake_no_adapter_report_does_not_claim_a_windows_api_call() {
    let mut snapshot = healthy_snapshot();
    snapshot.adapters.clear();

    let summary = summarize(&snapshot);

    assert_eq!(
        summary.evidence_report(),
        vec!["No network adapter was reported in this snapshot. Evidence: observed adapter count: 0."]
    );
}
