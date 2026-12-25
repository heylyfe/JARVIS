use std::env;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::Duration;

use network_diagnostics::{
    parse_rfc3339_utc, GamingHealthSnapshot, GamingHealthState, HealthHistory, HealthSummary,
    HistoryLimits, ProbeOutcome, ProbeTarget,
};

const USAGE: &str = concat!(
    "usage:\n",
    "  network-history --demo NEW_PATH\n",
    "  network-history --file PATH --at YYYY-MM-DDTHH:MM:SSZ"
);

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}\n{USAGE}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let arguments = env::args().skip(1).collect::<Vec<_>>();
    match arguments.as_slice() {
        [command, path] if command == "--demo" => run_demo(PathBuf::from(path)),
        [file_flag, path, at_flag, at] if file_flag == "--file" && at_flag == "--at" => {
            run_query(PathBuf::from(path), at)
        }
        _ => Err("expected --demo or --file with --at".to_string()),
    }
}

fn run_demo(path: PathBuf) -> Result<(), String> {
    let mut history = HealthHistory::create_new(path.clone(), HistoryLimits::default())
        .map_err(|error| error.to_string())?;
    let entries = [
        (Some(GamingHealthState::Good), "2026-01-01T00:00:00Z"),
        (Some(GamingHealthState::Unstable), "2026-01-01T00:01:00Z"),
        (Some(GamingHealthState::Bad), "2026-01-01T00:02:00Z"),
        (None, "2026-01-01T00:03:00Z"),
    ];
    for (index, (state, recorded_at)) in entries.iter().enumerate() {
        let recorded_at = parse_rfc3339_utc(recorded_at).map_err(|error| error.to_string())?;
        let snapshot = synthetic_snapshot(*state, index as u64 + 1);
        history
            .append_snapshot(&snapshot, recorded_at)
            .map_err(|error| error.to_string())?;
    }
    println!("mode=synthetic; no network queries or Windows network APIs were used");
    println!(
        "demo_file={} retained={}",
        path.display(),
        history.entries().len()
    );
    for query in [
        "2026-01-01T00:02:30Z",
        "2026-01-01T00:03:30Z",
        "2026-01-01T00:10:00Z",
    ] {
        let query_at = parse_rfc3339_utc(query).map_err(|error| error.to_string())?;
        let summary = history
            .summary_at(query_at)
            .map_err(|error| error.to_string())?;
        print_summary(&summary)?;
    }
    Ok(())
}

fn run_query(path: PathBuf, at: &str) -> Result<(), String> {
    let query_at =
        parse_rfc3339_utc(at).map_err(|error| format!("invalid --at timestamp: {error}"))?;
    let history = HealthHistory::load(path.clone(), HistoryLimits::default())
        .map_err(|error| format!("failed to load history {}: {error}", path.display()))?;
    let summary = history
        .summary_at(query_at)
        .map_err(|error| format!("failed to query history {}: {error}", path.display()))?;
    print_summary(&summary)
}

fn print_summary(summary: &HealthSummary) -> Result<(), String> {
    println!("{}", summary.line);
    println!("{}", summary.evidence);
    Ok(())
}

fn synthetic_snapshot(state: Option<GamingHealthState>, sequence: u64) -> GamingHealthSnapshot {
    let (replies, timeouts, fresh, reason) = match state {
        Some(GamingHealthState::Good) => (
            10,
            0,
            true,
            "synthetic good evidence: p95 22 ms and jitter 2 ms",
        ),
        Some(GamingHealthState::Unstable) => {
            (10, 0, true, "synthetic unstable evidence: jitter 40 ms")
        }
        Some(GamingHealthState::Bad) => (
            9,
            1,
            true,
            "synthetic bad evidence: 1/10 probes timed out; cause is not proven",
        ),
        None => (0, 0, false, "synthetic stale data; resume explicit polling"),
    };
    let samples = replies + timeouts;
    let target = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10));
    GamingHealthSnapshot {
        sequence,
        observed_at: Duration::from_secs(sequence * 2),
        target: ProbeTarget::Ip(target),
        resolved_target: Some(target),
        state,
        reason: reason.to_string(),
        fresh,
        samples,
        replies,
        timeouts,
        errors: 0,
        mean_rtt: (samples != 0).then(|| Duration::from_millis(20)),
        p95_rtt: (samples != 0).then(|| {
            Duration::from_millis(if state == Some(GamingHealthState::Good) {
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
