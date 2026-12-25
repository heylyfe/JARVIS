use std::{
    sync::Arc,
    time::Instant,
};

use jarvis_core::{
    adapters::{mock::MockSearchPort, SearchResult},
    diagnostics::current_process_memory,
    model::mock::ScriptedProvider,
    CancelToken, JarvisCore, ModelRole, ModelSpec, Result,
};
use jarvis_core::tools::ToolAdapters;

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<()> {
    let iterations = std::env::args()
        .nth(1)
        .map(|value| value.parse::<usize>())
        .transpose()
        .map_err(|_| jarvis_core::CoreError::InvalidInput("Iterations must be an integer".to_string()))?
        .unwrap_or(2_000)
        .clamp(100, 100_000);
    let search = MockSearchPort::new(vec![SearchResult {
        id: "synthetic:report".to_string(),
        title: "Synthetic report".to_string(),
        subtitle: "Benchmark fixture".to_string(),
        path: None,
        synthetic: true,
    }]);
    let adapters = ToolAdapters::new(
        Arc::new(search),
        Arc::new(jarvis_core::adapters::UnavailableMonitor),
        Arc::new(jarvis_core::adapters::UnavailableLauncher),
    );
    let mut deterministic = JarvisCore::builder()
        .with_adapters(adapters)
        .build()?;
    let cancel = CancelToken::new();
    let deterministic_samples = measure(&mut deterministic, "find report", iterations, &cancel)?;
    let memory_after_deterministic = current_process_memory();

    let (provider, handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"No action.\"}".to_string(),
    );
    let mut builder = JarvisCore::builder();
    builder.register_model(
        ModelSpec {
            id: "scripted-benchmark".to_string(),
            role: ModelRole::Core,
            estimated_resident_bytes: 1024 * 1024,
            estimated_dedicated_vram_bytes: 0,
            estimated_shared_vram_bytes: 0,
            context_tokens: 2048,
        },
        Box::new(provider),
    )?;
    builder.set_core_model("scripted-benchmark")?;
    let mut modeled = builder.build()?;
    let model_iterations = (iterations / 4).max(100);
    let model_samples = measure(&mut modeled, "please advise", model_iterations, &cancel)?;
    let memory_after_model = current_process_memory();

    println!("hardware=linux-sandbox-not-owner-pc");
    println!("deterministic_iterations={iterations} {}", stats("deterministic", &deterministic_samples));
    println!("scripted_model_iterations={model_iterations} {}", stats("scripted_model", &model_samples));
    println!("scripted_model_loads={} completions={}", handle.load_count(), handle.complete_count());
    println!("memory_after_deterministic={memory_after_deterministic:?}");
    println!("memory_after_scripted_model={memory_after_model:?}");
    println!("execution_watchdog=shared-global-scheduler; one lazy thread after first tool execution");
    println!("memory_scope=current-process-all-threads; no child processes; virtual size includes thread/runtime reservations; scripted model usage is not measured inference; VRAM unavailable");
    Ok(())
}

fn measure(
    core: &mut JarvisCore,
    input: &str,
    iterations: usize,
    cancel: &CancelToken,
) -> Result<Vec<f64>> {
    for _ in 0..10 {
        core.handle_text(input, cancel)?;
    }
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let started = Instant::now();
        core.handle_text(input, cancel)?;
        samples.push(started.elapsed().as_secs_f64() * 1_000_000.0);
    }
    Ok(samples)
}

fn stats(name: &str, samples: &[f64]) -> String {
    let mut sorted = samples.to_vec();
    sorted.sort_by(|left, right| left.total_cmp(right));
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    format!(
        "name={name} mean_us={mean:.2} p50_us={:.2} p95_us={:.2} max_us={:.2}",
        percentile(&sorted, 0.50),
        percentile(&sorted, 0.95),
        sorted.last().copied().unwrap_or(0.0)
    )
}

fn percentile(sorted: &[f64], percentile: f64) -> f64 {
    let index = ((sorted.len().saturating_sub(1)) as f64 * percentile).round() as usize;
    sorted.get(index).copied().unwrap_or(0.0)
}
