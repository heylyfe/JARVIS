use std::net::{IpAddr, Ipv4Addr};

use network_diagnostics::{summarize, Adapter, AdapterState, Connectivity, DnsProbe, Snapshot};

#[cfg(windows)]
use network_diagnostics::{NetworkDiagnostics, WindowsDiagnostics};

const SCENARIOS: &str =
    "healthy|no-adapter|no-gateway|dns-not-configured|dns-failing|captive-portal";

fn main() {
    if let Err((code, message)) = run() {
        eprintln!("error: {message}");
        std::process::exit(code);
    }
}

fn run() -> Result<(), (i32, String)> {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    match arguments.as_slice() {
        [flag, scenario] if flag == "--fake" => {
            let snapshot = fake_snapshot(scenario).map_err(|message| (2, message))?;
            println!("mode=synthetic; no Windows APIs or network queries were used");
            print_snapshot("synthetic sample", &snapshot);
            Ok(())
        }
        [] => live().map_err(|message| (1, message)),
        _ => Err((2, usage())),
    }
}

#[cfg(windows)]
fn live() -> Result<(), String> {
    println!("mode=live; each sample may send a DNS query for example.com");
    let mut diagnostics = WindowsDiagnostics::new();
    for index in 0..2 {
        if index == 1 {
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        let snapshot = diagnostics.sample().map_err(|error| error.to_string())?;
        print_snapshot(&format!("live sample {}", index + 1), &snapshot);
    }
    Ok(())
}

#[cfg(not(windows))]
fn live() -> Result<(), String> {
    Err(format!(
        "live sampling requires Windows; use --fake <{SCENARIOS}>"
    ))
}

fn print_snapshot(label: &str, snapshot: &Snapshot) {
    println!("== {label} ==");
    for adapter in &snapshot.adapters {
        println!(
            "adapter id={:?} name={:?} state={:?} kind={:?} addresses={:?} gateways={:?} dns_servers={:?} performance={:?}",
            adapter.id,
            adapter.name,
            adapter.state,
            adapter.kind,
            adapter.addresses,
            adapter.gateways,
            adapter.dns_servers,
            adapter.performance
        );
    }
    println!(
        "connectivity=0x{:X} internet={} local={}",
        snapshot.connectivity.bits(),
        snapshot.connectivity.has_internet(),
        snapshot.connectivity.has_local_connectivity()
    );
    println!("dns={:?}", snapshot.dns);
    println!("metered={:?}", snapshot.metered);
    for issue in &snapshot.issues {
        println!(
            "issue adapter={:?} operation={} status={} message={}",
            issue.adapter_id, issue.operation, issue.status, issue.message
        );
    }
    let summary = summarize(snapshot);
    println!("headline={}", summary.headline());
    for line in summary.evidence_report() {
        println!("{line}");
    }
}

fn fake_snapshot(scenario: &str) -> Result<Snapshot, String> {
    let mut adapter = Adapter::new("fake-adapter", "Fake Wi-Fi");
    adapter.state = AdapterState::Up;
    adapter.addresses.push(address(10));
    adapter.gateways.push(address(1));
    adapter.dns_servers.push(address(1));
    let (adapters, connectivity, dns) = match scenario {
        "healthy" => (
            vec![adapter],
            connectivity(Connectivity::IPV4_SUBNET | Connectivity::IPV4_INTERNET),
            DnsProbe::success("example.com"),
        ),
        "no-adapter" => (
            Vec::new(),
            Connectivity::default(),
            DnsProbe::not_configured(),
        ),
        "no-gateway" => {
            adapter.gateways.clear();
            (
                vec![adapter],
                connectivity(Connectivity::IPV4_SUBNET),
                DnsProbe::success("example.com"),
            )
        }
        "dns-not-configured" => {
            adapter.dns_servers.clear();
            (
                vec![adapter],
                connectivity(Connectivity::IPV4_INTERNET),
                DnsProbe::not_configured(),
            )
        }
        "dns-failing" => (
            vec![adapter],
            connectivity(Connectivity::IPV4_SUBNET | Connectivity::IPV4_INTERNET),
            DnsProbe::failed("example.com", 9003),
        ),
        "captive-portal" => (
            vec![adapter],
            connectivity(Connectivity::IPV4_SUBNET | Connectivity::IPV4_LOCAL_NETWORK),
            DnsProbe::success("example.com"),
        ),
        _ => return Err(usage()),
    };
    Ok(Snapshot::new(adapters, connectivity, dns))
}

fn connectivity(bits: u32) -> Connectivity {
    Connectivity::new(bits)
}

fn address(last_octet: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(192, 168, 1, last_octet))
}

fn usage() -> String {
    format!("usage: cargo run --example inspect -- [--fake <{SCENARIOS}>]")
}
