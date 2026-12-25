#![cfg(windows)]

use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

use network_diagnostics::{PingProbe, ProbeTarget, WindowsDiagnostics, WindowsPingProbe};

#[test]
fn constructor_opens_and_closes_pdh() {
    let _diagnostics = WindowsDiagnostics::new();
}

#[test]
fn constructor_rejects_invalid_dns_names() {
    assert!(WindowsDiagnostics::with_dns_query("").is_err());
    assert!(WindowsDiagnostics::with_dns_query("bad\0name").is_err());
}

#[test]
fn gaming_probe_rejects_invalid_targets_before_network_access() {
    let mut probe = WindowsPingProbe;
    let payload = [0_u8; 32];
    let ipv6 = probe
        .probe(
            &ProbeTarget::Ip(IpAddr::V6(Ipv6Addr::LOCALHOST)),
            Duration::from_secs(1),
            &payload,
        )
        .unwrap_err();
    assert_eq!(ipv6.operation, "ProbeTarget::validate");

    let hostname = probe
        .probe(
            &ProbeTarget::hostname("bad\0name"),
            Duration::from_secs(1),
            &payload,
        )
        .unwrap_err();
    assert_eq!(hostname.operation, "ProbeTarget::validate");
}
