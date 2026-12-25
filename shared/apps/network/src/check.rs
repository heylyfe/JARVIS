use std::error::Error;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use crate::{
    Adapter, AdapterKind, AdapterState, DiagnosticError, DnsOutcome, NetworkDiagnostics, PingProbe,
    ProbeError, ProbeOutcome, ProbeReport, ProbeTarget, PublicDnsProvider, Snapshot, TargetError,
};

pub const SLOW_CHECK_PROBE_TIMEOUT: Duration = Duration::from_millis(750);
const HIGH_GATEWAY_RTT: Duration = Duration::from_millis(50);
const HIGH_PATH_RTT: Duration = Duration::from_millis(150);
const RELATIVE_WEBSITE_RTT: Duration = Duration::from_millis(50);
const CHECK_PAYLOAD: [u8; 32] = [0; 32];
const HEURISTIC_CAVEAT: &str = "Heuristic only: single DNS/ICMP probes can be blocked or rate-limited; this does not prove the cause. Nothing was changed or uploaded.";
const MIXED_CAVEAT: &str = "Mixed or incomplete evidence; an ICMP timeout or error can mean blocking rather than loss. No cause is proven; nothing was changed or uploaded.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckVerdict {
    Wifi,
    Router,
    Provider,
    Website,
    Inconclusive,
}

impl CheckVerdict {
    pub const fn answer(self) -> &'static str {
        match self {
            Self::Wifi => "Likely my Wi-Fi.",
            Self::Router => "Likely my router.",
            Self::Provider => "Likely my provider (internet path).",
            Self::Website => "Likely that website.",
            Self::Inconclusive => "No single cause is proven.",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckMetric {
    pub label: &'static str,
    pub value: String,
}

impl CheckMetric {
    fn new(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label,
            value: value.into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckResult {
    pub verdict: CheckVerdict,
    pub answer: &'static str,
    pub metrics: Vec<CheckMetric>,
    pub caveat: String,
}

impl CheckResult {
    fn new(verdict: CheckVerdict, metrics: Vec<CheckMetric>, caveat: impl Into<String>) -> Self {
        Self {
            verdict,
            answer: verdict.answer(),
            metrics,
            caveat: caveat.into(),
        }
    }

    pub fn evidence_text(&self) -> String {
        let mut text = self
            .metrics
            .iter()
            .map(|metric| format!("{}: {}", metric.label, metric.value))
            .collect::<Vec<_>>()
            .join("\n");
        if !self.caveat.is_empty() {
            text.push_str("\n\n");
            text.push_str(&self.caveat);
        }
        text
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckError {
    InvalidTarget(TargetError),
    Collection(DiagnosticError),
}

impl fmt::Display for CheckError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTarget(error) => write!(formatter, "invalid website hostname: {error}"),
            Self::Collection(error) => write!(formatter, "could not read network state: {error}"),
        }
    }
}

impl Error for CheckError {}

impl From<TargetError> for CheckError {
    fn from(error: TargetError) -> Self {
        Self::InvalidTarget(error)
    }
}

impl From<DiagnosticError> for CheckError {
    fn from(error: DiagnosticError) -> Self {
        Self::Collection(error)
    }
}

/// The name in a pasted address: `https://example.com/a?b` is `example.com`.
pub fn website_name(address: &str) -> &str {
    let address = address.trim();
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let (name, port) = host.rsplit_once(':').unwrap_or((host, ""));
    let name = if port.bytes().all(|byte| byte.is_ascii_digit()) {
        name
    } else {
        host
    };
    name.strip_suffix('.').unwrap_or(name)
}

pub fn website_probe_target(website: &str) -> Result<ProbeTarget, TargetError> {
    let website = website.trim();
    let target = ProbeTarget::hostname(website);
    target.validate()?;
    let valid = website.split('.').all(|label| {
        !label.is_empty()
            && label.chars().count() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    });
    if valid {
        Ok(target)
    } else {
        Err(TargetError::InvalidHostname)
    }
}

pub fn run_slow_check(
    diagnostics: &mut dyn NetworkDiagnostics,
    ping: &mut dyn PingProbe,
    website: &str,
) -> Result<CheckResult, CheckError> {
    let website_target = website_probe_target(website)?;
    let snapshot = diagnostics.sample()?;
    Ok(check_snapshot(&snapshot, ping, website_target))
}

fn check_snapshot(
    snapshot: &Snapshot,
    ping: &mut dyn PingProbe,
    website_target: ProbeTarget,
) -> CheckResult {
    let Some(adapter) = select_adapter(&snapshot.adapters) else {
        return CheckResult::new(
            CheckVerdict::Inconclusive,
            vec![CheckMetric::new("Adapters", "none reported")],
            "No adapter was reported in this sample; that does not prove hardware is absent. No probes were sent.",
        );
    };
    let mut metrics = base_metrics(snapshot, adapter);
    if !adapter.is_up() {
        let verdict = if adapter.kind == AdapterKind::Wireless {
            CheckVerdict::Wifi
        } else {
            CheckVerdict::Inconclusive
        };
        return CheckResult::new(
            verdict,
            metrics,
            "The selected adapter is not up. No ICMP probes were sent; adapter state alone does not prove hardware failure.",
        );
    }
    if adapter.addresses.is_empty() {
        let verdict = if adapter.kind == AdapterKind::Wireless {
            CheckVerdict::Wifi
        } else {
            CheckVerdict::Router
        };
        return CheckResult::new(
            verdict,
            metrics,
            "The selected adapter is up but has no IP address. DHCP, router, association, or manual-configuration failure is also possible; no ICMP probes were sent.",
        );
    }
    let Some(gateway) = ipv4_gateway(adapter) else {
        let verdict = if adapter.gateways.is_empty() {
            CheckVerdict::Router
        } else {
            CheckVerdict::Inconclusive
        };
        let caveat = if adapter.gateways.is_empty() {
            "The up adapter has no gateway. Wi-Fi association, DHCP, or manual configuration can also cause this; no external probes were sent."
        } else {
            "Only an IPv6 gateway was reported; this check supports IPv4 ICMP only, so it cannot localize the problem."
        };
        return CheckResult::new(verdict, metrics, caveat);
    };

    let gateway_probe = probe(ping, "Router RTT", ProbeTarget::Ip(IpAddr::V4(gateway)));
    metrics.push(gateway_probe.metric());
    if gateway_probe.is_error() {
        return CheckResult::new(CheckVerdict::Inconclusive, metrics, MIXED_CAVEAT);
    }
    if gateway_probe.is_timeout() {
        return CheckResult::new(
            CheckVerdict::Inconclusive,
            metrics,
            "The router did not answer ICMP. Wi-Fi, the router, a firewall, or ICMP blocking can all cause this; no external probes were sent and no cause is proven.",
        );
    }
    if let Some(round_trip) = gateway_probe.reply() {
        if round_trip >= HIGH_GATEWAY_RTT {
            let verdict = if adapter.kind == AdapterKind::Wireless {
                CheckVerdict::Wifi
            } else {
                CheckVerdict::Router
            };
            return CheckResult::new(
                verdict,
                metrics,
                format!("{HEURISTIC_CAVEAT} High gateway RTT can come from Wi-Fi interference or router load; no external probes were sent."),
            );
        }
    }

    let provider_probe = probe(
        ping,
        "Provider path RTT",
        ProbeTarget::public_dns(PublicDnsProvider::Cloudflare),
    );
    metrics.push(provider_probe.metric());
    let website_probe = probe(ping, "Website RTT", website_target);
    metrics.push(website_probe.metric());
    let verdict = classify_external(snapshot, &provider_probe, &website_probe);
    let caveat = match verdict {
        CheckVerdict::Provider => format!("{HEURISTIC_CAVEAT} The public-DNS target measures an internet path; it does not identify your ISP."),
        CheckVerdict::Website => HEURISTIC_CAVEAT.to_string(),
        CheckVerdict::Inconclusive if provider_probe.reply().is_some()
            && website_probe.reply().is_some() =>
        {
            "All completed replies were below the heuristic thresholds, or the evidence was mixed. This does not prove the connection is healthy; nothing was changed or uploaded.".to_string()
        }
        CheckVerdict::Inconclusive
            if provider_probe.reply().is_some() && website_probe.is_timeout() =>
        {
            "Your connection answers normally. The website did not answer the ping, and many websites never do. If it is slow for you, try it on your phone without Wi-Fi: slow there too means it is the website. Nothing was changed or uploaded.".to_string()
        }
        _ => MIXED_CAVEAT.to_string(),
    };
    CheckResult::new(verdict, metrics, caveat)
}

fn classify_external(
    snapshot: &Snapshot,
    provider: &ProbeEvidence,
    website: &ProbeEvidence,
) -> CheckVerdict {
    if provider.is_error() || website.is_error() {
        return CheckVerdict::Inconclusive;
    }
    match (provider.reply(), website.reply()) {
        (Some(provider_rtt), Some(website_rtt)) => {
            let provider_slow = provider_rtt >= HIGH_PATH_RTT;
            let website_slow = website_rtt >= HIGH_PATH_RTT
                || (website_rtt >= RELATIVE_WEBSITE_RTT
                    && website_rtt >= provider_rtt.saturating_mul(3));
            match (provider_slow, website_slow) {
                (true, true) => CheckVerdict::Provider,
                (false, true) => CheckVerdict::Website,
                _ => CheckVerdict::Inconclusive,
            }
        }
        (Some(provider_rtt), None) if website.is_timeout() => {
            // Silence is no sign of trouble: many websites never answer a ping.
            if provider_rtt >= HIGH_PATH_RTT {
                CheckVerdict::Provider
            } else {
                CheckVerdict::Inconclusive
            }
        }
        (None, Some(website_rtt)) if provider.is_timeout() => {
            if website_rtt >= HIGH_PATH_RTT {
                CheckVerdict::Provider
            } else {
                CheckVerdict::Inconclusive
            }
        }
        (None, None) if provider.is_timeout() && website.is_timeout() => {
            if snapshot.connectivity.has_internet() {
                CheckVerdict::Inconclusive
            } else {
                CheckVerdict::Provider
            }
        }
        _ => CheckVerdict::Inconclusive,
    }
}

fn select_adapter(adapters: &[Adapter]) -> Option<&Adapter> {
    adapters
        .iter()
        .filter(|adapter| adapter.is_up() && ipv4_gateway(adapter).is_some())
        .min_by_key(|adapter| adapter_priority(adapter.kind))
        .or_else(|| {
            adapters
                .iter()
                .filter(|adapter| adapter.is_up())
                .min_by_key(|adapter| adapter_priority(adapter.kind))
        })
        .or_else(|| {
            adapters
                .iter()
                .find(|adapter| adapter.kind == AdapterKind::Wireless)
        })
        .or_else(|| adapters.first())
}

fn adapter_priority(kind: AdapterKind) -> u8 {
    match kind {
        // Windows normally sends traffic over the cable when both are connected.
        AdapterKind::Ethernet => 0,
        AdapterKind::Wireless => 1,
        AdapterKind::Other(_) => 2,
        AdapterKind::Tunnel => 3,
        AdapterKind::Loopback => 4,
    }
}

fn ipv4_gateway(adapter: &Adapter) -> Option<Ipv4Addr> {
    adapter.gateways.iter().find_map(|address| match address {
        IpAddr::V4(address) => Some(*address),
        IpAddr::V6(_) => None,
    })
}

fn base_metrics(snapshot: &Snapshot, adapter: &Adapter) -> Vec<CheckMetric> {
    let mut metrics = vec![
        CheckMetric::new(
            "Adapter",
            format!(
                "{}; {}; {}",
                adapter.name,
                adapter_kind(adapter.kind),
                adapter_state(adapter.state)
            ),
        ),
        CheckMetric::new(
            "Link speed",
            format_link_speed(
                adapter
                    .transmit_link_speed_bps
                    .or(adapter.receive_link_speed_bps),
            ),
        ),
        CheckMetric::new("DNS", format_dns(snapshot)),
        CheckMetric::new(
            "Windows Internet flag",
            if snapshot.connectivity.has_internet() {
                "yes"
            } else {
                "no"
            },
        ),
    ];
    if !snapshot.issues.is_empty() {
        metrics.push(CheckMetric::new(
            "Collection warnings",
            snapshot.issues.len().to_string(),
        ));
    }
    metrics
}

fn adapter_kind(kind: AdapterKind) -> &'static str {
    match kind {
        AdapterKind::Ethernet => "Ethernet",
        AdapterKind::Wireless => "wireless",
        AdapterKind::Tunnel => "tunnel",
        AdapterKind::Loopback => "loopback",
        AdapterKind::Other(_) => "other",
    }
}

fn adapter_state(state: AdapterState) -> &'static str {
    match state {
        AdapterState::Up => "up",
        AdapterState::Down => "down",
        AdapterState::Testing => "testing",
        AdapterState::Dormant => "dormant",
        AdapterState::NotPresent => "not present",
        AdapterState::LowerLayerDown => "lower layer down",
        AdapterState::Unknown => "unknown",
    }
}

fn format_link_speed(bits_per_second: Option<u64>) -> String {
    match bits_per_second {
        Some(value) if value >= 1_000_000_000 => {
            format!("{:.1} Gb/s", value as f64 / 1_000_000_000.0)
        }
        Some(value) if value >= 1_000_000 => {
            format!("{:.0} Mb/s", value as f64 / 1_000_000.0)
        }
        Some(value) => format!("{value} b/s"),
        None => "unavailable".to_string(),
    }
}

fn format_dns(snapshot: &Snapshot) -> String {
    match snapshot.dns.outcome {
        DnsOutcome::Success => format!("{} resolved", snapshot.dns.name),
        DnsOutcome::Failed { status } => {
            format!("{} failed with status {status}", snapshot.dns.name)
        }
        DnsOutcome::NotConfigured => "not configured".to_string(),
    }
}

struct ProbeEvidence {
    label: &'static str,
    target: ProbeTarget,
    result: Result<ProbeReport, ProbeError>,
}

impl ProbeEvidence {
    fn reply(&self) -> Option<Duration> {
        match &self.result {
            Ok(ProbeReport {
                outcome: ProbeOutcome::Reply(round_trip),
                ..
            }) => Some(*round_trip),
            _ => None,
        }
    }

    fn is_timeout(&self) -> bool {
        matches!(
            self.result,
            Ok(ProbeReport {
                outcome: ProbeOutcome::Timeout,
                ..
            })
        )
    }

    fn is_error(&self) -> bool {
        match &self.result {
            Err(_) => true,
            Ok(report) => report.outcome == ProbeOutcome::Error,
        }
    }

    fn metric(&self) -> CheckMetric {
        let value = match &self.result {
            Ok(ProbeReport {
                outcome: ProbeOutcome::Reply(round_trip),
                resolved_target,
            }) => {
                let resolved = resolved_target.map_or_else(
                    || "resolved address unavailable".to_string(),
                    |address| format!("resolved {address}"),
                );
                format!(
                    "{:.1} ms to {}; {resolved}",
                    round_trip.as_secs_f64() * 1000.0,
                    self.target
                )
            }
            Ok(ProbeReport {
                outcome: ProbeOutcome::Timeout,
                ..
            }) => format!(
                "timeout after {} ms to {}; ICMP may be blocked",
                SLOW_CHECK_PROBE_TIMEOUT.as_millis(),
                self.target
            ),
            Ok(ProbeReport {
                outcome: ProbeOutcome::Error,
                ..
            }) => format!("probe error for {}; no RTT", self.target),
            Err(error) => format!("{error}; target {}", self.target),
        };
        CheckMetric::new(self.label, value)
    }
}

fn probe(ping: &mut dyn PingProbe, label: &'static str, target: ProbeTarget) -> ProbeEvidence {
    let result = ping.probe(&target, SLOW_CHECK_PROBE_TIMEOUT, &CHECK_PAYLOAD);
    ProbeEvidence {
        label,
        target,
        result,
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::*;
    use crate::{Connectivity, DnsProbe, FakeDiagnostics, FakePingProbe, ProbeError, ProbeTarget};

    fn up_adapter(kind: AdapterKind) -> Adapter {
        let mut adapter = Adapter::new("adapter-1", "Fake connection");
        adapter.kind = kind;
        adapter.state = AdapterState::Up;
        adapter.transmit_link_speed_bps = Some(866_000_000);
        adapter.addresses = vec![IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20))];
        adapter.gateways = vec![IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))];
        adapter.dns_servers = vec![IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))];
        adapter
    }

    fn snapshot(adapter: Adapter) -> Snapshot {
        Snapshot::new(
            vec![adapter],
            Connectivity::new(Connectivity::IPV4_LOCAL_NETWORK | Connectivity::IPV4_INTERNET),
            DnsProbe::success("example.com"),
        )
    }

    fn run_with(
        snapshot: Snapshot,
        outcomes: impl IntoIterator<Item = ProbeOutcome>,
    ) -> (CheckResult, FakePingProbe) {
        let mut diagnostics = FakeDiagnostics::new(snapshot);
        let mut ping = FakePingProbe::new(outcomes);
        let result = run_slow_check(&mut diagnostics, &mut ping, "example.com")
            .expect("fake slow check should succeed");
        (result, ping)
    }

    fn reply(milliseconds: u64) -> ProbeOutcome {
        ProbeOutcome::Reply(Duration::from_millis(milliseconds))
    }

    #[test]
    fn healthy_replies_are_inconclusive_and_use_three_bounded_probes() {
        let (result, ping) = run_with(
            snapshot(up_adapter(AdapterKind::Wireless)),
            [reply(5), reply(20), reply(40)],
        );

        assert_eq!(result.verdict, CheckVerdict::Inconclusive);
        assert_eq!(result.answer, "No single cause is proven.");
        assert_eq!(ping.call_count(), 3);
        let requests = ping.requests();
        assert_eq!(
            requests[0].target,
            ProbeTarget::Ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)))
        );
        assert_eq!(
            requests[1].target,
            ProbeTarget::public_dns(PublicDnsProvider::Cloudflare)
        );
        assert_eq!(requests[2].target, ProbeTarget::hostname("example.com"));
        assert!(requests.iter().all(|request| {
            request.timeout == SLOW_CHECK_PROBE_TIMEOUT && request.payload == vec![0; 32]
        }));
        assert!(result.evidence_text().contains("Router RTT: 5.0 ms"));
        assert!(result
            .evidence_text()
            .contains("Provider path RTT: 20.0 ms"));
        assert!(result.evidence_text().contains("Website RTT: 40.0 ms"));
    }

    #[test]
    fn down_wireless_adapter_is_wifi_without_any_probe() {
        let mut adapter = up_adapter(AdapterKind::Wireless);
        adapter.state = AdapterState::Down;
        adapter.addresses.clear();
        adapter.gateways.clear();
        let (result, ping) = run_with(snapshot(adapter), []);

        assert_eq!(result.verdict, CheckVerdict::Wifi);
        assert_eq!(result.answer, "Likely my Wi-Fi.");
        assert_eq!(ping.call_count(), 0);
    }

    #[test]
    fn missing_gateway_is_router_without_external_probes() {
        let mut adapter = up_adapter(AdapterKind::Wireless);
        adapter.gateways.clear();
        let (result, ping) = run_with(snapshot(adapter), []);

        assert_eq!(result.verdict, CheckVerdict::Router);
        assert_eq!(result.answer, "Likely my router.");
        assert_eq!(ping.call_count(), 0);
    }

    #[test]
    fn high_wireless_gateway_rtt_is_wifi_and_stops_external_probes() {
        let (result, ping) = run_with(snapshot(up_adapter(AdapterKind::Wireless)), [reply(80)]);

        assert_eq!(result.verdict, CheckVerdict::Wifi);
        assert_eq!(ping.call_count(), 1);
    }

    #[test]
    fn high_wired_gateway_rtt_is_router_and_stops_external_probes() {
        let (result, ping) = run_with(snapshot(up_adapter(AdapterKind::Ethernet)), [reply(80)]);

        assert_eq!(result.verdict, CheckVerdict::Router);
        assert_eq!(ping.call_count(), 1);
    }

    #[test]
    fn gateway_timeout_is_inconclusive_and_skips_external_probes() {
        let (result, ping) = run_with(
            snapshot(up_adapter(AdapterKind::Wireless)),
            [ProbeOutcome::Timeout],
        );

        assert_eq!(result.verdict, CheckVerdict::Inconclusive);
        assert_eq!(ping.call_count(), 1);
        assert!(result.caveat.contains("ICMP blocking"));
    }

    #[test]
    fn high_provider_and_website_rtt_is_provider() {
        let (result, ping) = run_with(
            snapshot(up_adapter(AdapterKind::Wireless)),
            [reply(5), reply(200), reply(220)],
        );

        assert_eq!(result.verdict, CheckVerdict::Provider);
        assert_eq!(result.answer, "Likely my provider (internet path).");
        assert_eq!(ping.call_count(), 3);
        assert!(result.caveat.contains("does not identify your ISP"));
    }

    #[test]
    fn website_only_high_rtt_is_website() {
        let (result, _) = run_with(
            snapshot(up_adapter(AdapterKind::Wireless)),
            [reply(5), reply(20), reply(200)],
        );

        assert_eq!(result.verdict, CheckVerdict::Website);
        assert_eq!(result.answer, "Likely that website.");
    }

    #[test]
    fn relative_website_rtt_is_website_below_absolute_threshold() {
        let (result, _) = run_with(
            snapshot(up_adapter(AdapterKind::Wireless)),
            [reply(5), reply(20), reply(60)],
        );

        assert_eq!(result.verdict, CheckVerdict::Website);
    }

    #[test]
    fn a_pasted_address_is_cut_to_its_name() {
        for (typed, name) in [
            (" https://example.com/a/b?c=d#e ", "example.com"),
            ("http://example.com:8080", "example.com"),
            ("example.com.", "example.com"),
            ("example.com", "example.com"),
        ] {
            assert_eq!(website_name(typed), name);
        }
        assert!(website_probe_target(website_name("not a site")).is_err());
        assert!(website_probe_target(website_name("https://")).is_err());
    }

    #[test]
    fn a_website_that_ignores_the_ping_is_not_blamed() {
        let (result, _) = run_with(
            snapshot(up_adapter(AdapterKind::Wireless)),
            [reply(5), reply(20), ProbeOutcome::Timeout],
        );

        assert_eq!(result.verdict, CheckVerdict::Inconclusive);
        assert!(result.caveat.contains("many websites never do"));
    }

    #[test]
    fn external_timeouts_without_windows_internet_flag_are_provider() {
        let mut snapshot = snapshot(up_adapter(AdapterKind::Wireless));
        snapshot.connectivity = Connectivity::new(Connectivity::IPV4_LOCAL_NETWORK);
        let (result, _) = run_with(
            snapshot,
            [reply(5), ProbeOutcome::Timeout, ProbeOutcome::Timeout],
        );

        assert_eq!(result.verdict, CheckVerdict::Provider);
    }

    #[test]
    fn external_timeouts_with_windows_internet_flag_remain_inconclusive() {
        let (result, _) = run_with(
            snapshot(up_adapter(AdapterKind::Wireless)),
            [reply(5), ProbeOutcome::Timeout, ProbeOutcome::Timeout],
        );

        assert_eq!(result.verdict, CheckVerdict::Inconclusive);
    }

    #[test]
    fn the_cable_is_checked_when_wifi_is_also_connected() {
        let mut both = snapshot(up_adapter(AdapterKind::Wireless));
        both.adapters.push(up_adapter(AdapterKind::Ethernet));
        let (result, _) = run_with(both, [reply(80)]);

        assert_eq!(result.verdict, CheckVerdict::Router);
    }

    #[test]
    fn probe_error_is_visible_and_inconclusive() {
        let mut diagnostics = FakeDiagnostics::new(snapshot(up_adapter(AdapterKind::Wireless)));
        let mut ping = FakePingProbe::new([reply(5), reply(20)]);
        ping.push_error(ProbeError::new("fake", Some(1234), "injected failure"));

        let result = run_slow_check(&mut diagnostics, &mut ping, "example.com")
            .expect("probe errors are evidence, not collector failures");

        assert_eq!(result.verdict, CheckVerdict::Inconclusive);
        assert!(result.evidence_text().contains("injected failure"));
    }

    #[test]
    fn ipv6_only_gateway_is_inconclusive_without_a_probe() {
        let mut adapter = up_adapter(AdapterKind::Wireless);
        adapter.addresses = vec![IpAddr::V6(Ipv6Addr::LOCALHOST)];
        adapter.gateways = vec![IpAddr::V6(Ipv6Addr::LOCALHOST)];
        let (result, ping) = run_with(snapshot(adapter), []);

        assert_eq!(result.verdict, CheckVerdict::Inconclusive);
        assert_eq!(ping.call_count(), 0);
        assert!(result.caveat.contains("IPv4 ICMP only"));
    }

    #[test]
    fn invalid_website_does_not_sample_or_probe() {
        for website in [
            "",
            "https://example.com",
            "bad host",
            "-bad.example",
            "bad-.example",
            "bad_.example",
            "example..com",
        ] {
            let mut diagnostics = FakeDiagnostics::default();
            let mut ping = FakePingProbe::default();

            let error = run_slow_check(&mut diagnostics, &mut ping, website).unwrap_err();

            assert_eq!(
                error,
                CheckError::InvalidTarget(TargetError::InvalidHostname),
                "{website}"
            );
            assert_eq!(ping.call_count(), 0, "{website}");
        }
    }

    #[test]
    fn collection_error_is_returned_without_probes() {
        let failure = DiagnosticError::new("fake sample", 42, "injected");
        let mut diagnostics = FakeDiagnostics::from_results([Err(failure.clone())]);
        let mut ping = FakePingProbe::default();

        let error = run_slow_check(&mut diagnostics, &mut ping, "example.com").unwrap_err();

        assert_eq!(error, CheckError::Collection(failure));
        assert_eq!(ping.call_count(), 0);
    }
}
