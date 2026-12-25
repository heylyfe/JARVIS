use std::time::Duration;

use network_diagnostics::{
    reconcile_closed_window, AttributedUsage, LatencySeries, ProbeOutcome, ProbeSample,
    UsageTotals, UsageWindow,
};

fn main() {
    println!("mode=synthetic; no Windows APIs or network queries were used");
    let latency = LatencySeries::new(vec![
        ProbeSample::new(
            Duration::ZERO,
            ProbeOutcome::Reply(Duration::from_millis(10)),
        ),
        ProbeSample::new(
            Duration::from_secs(1),
            ProbeOutcome::Reply(Duration::from_millis(20)),
        ),
        ProbeSample::new(Duration::from_secs(2), ProbeOutcome::Timeout),
        ProbeSample::new(Duration::from_secs(3), ProbeOutcome::Error),
        ProbeSample::new(
            Duration::from_secs(4),
            ProbeOutcome::Reply(Duration::from_millis(30)),
        ),
        ProbeSample::new(
            Duration::from_secs(5),
            ProbeOutcome::Reply(Duration::from_millis(40)),
        ),
    ])
    .expect("ordered synthetic probes");
    print!("{}", latency.render(6));
    let latency_advice = latency.advice();
    println!("latency advice: {}", latency_advice.message);
    println!("latency evidence: {}", latency_advice.evidence);

    let window = UsageWindow {
        start_unix_seconds: 0,
        end_unix_seconds: 3600,
        granularity_seconds: 3600,
        aggregate: UsageTotals::new(1000, 1000),
        attributed: vec![
            AttributedUsage::new("browser", "Browser", UsageTotals::new(600, 200)),
            AttributedUsage::new("browser", "Browser", UsageTotals::new(50, 50)),
            AttributedUsage::new("chat", "Chat", UsageTotals::new(100, 100)),
        ],
    };
    let usage = reconcile_closed_window(&window, 3600).expect("closed synthetic usage window");
    print!("{}", usage.render(10));
    let usage_advice = usage.advice();
    println!("usage advice: {}", usage_advice.message);
    println!("usage evidence: {}", usage_advice.evidence);
}
