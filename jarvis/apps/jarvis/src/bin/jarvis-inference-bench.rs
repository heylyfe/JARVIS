use std::{path::PathBuf, time::Instant};

use jarvis_core::{
    model::parse_model_intent, CancelToken, CoreError, IntentSchemaMode, LlamaServerConfig,
    LlamaServerProvider, ModelProvider, ModelRequest, ModelRole, ModelSpec, Result,
};

struct Options {
    server: PathBuf,
    model: PathBuf,
    key_file: PathBuf,
    port: u16,
    threads: Option<usize>,
    context_tokens: usize,
    iterations: usize,
    prompt: String,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<()> {
    let Some(options) = parse_options()? else {
        print_usage();
        return Ok(());
    };
    let model_bytes = std::fs::metadata(&options.model)
        .map_err(|error| CoreError::InvalidInput(format!("Cannot inspect model: {error}")))?
        .len();
    let mut config = LlamaServerConfig::new(
        options.server,
        options.model,
        options.key_file,
        options.port,
    );
    config.threads = options.threads;
    config.measure_first_token = std::env::var("JARVIS_MEASURE_TTFT").is_ok_and(|value| value != "0");
    if let Ok(value) = std::env::var("JARVIS_PROMPT_CACHE") {
        config.prompt_cache = value != "0";
    }
    if let Ok(value) = std::env::var("JARVIS_CACHE_RAM_MIB") {
        config.cache_ram_mib = value.parse().map_err(|_| {
            CoreError::InvalidInput("JARVIS_CACHE_RAM_MIB must be an integer".to_string())
        })?;
    }
    if let Ok(value) = std::env::var("JARVIS_SCHEMA_MODE") {
        config.intent_schema_mode = match value.as_str() {
            "legacy" => IntentSchemaMode::Legacy,
            "gbnf" => IntentSchemaMode::Gbnf,
            _ => {
                return Err(CoreError::InvalidInput(
                    "JARVIS_SCHEMA_MODE must be legacy or gbnf".to_string(),
                ))
            }
        };
    }
    let spec = ModelSpec {
        id: "real-inference-benchmark".to_string(),
        role: ModelRole::Core,
        estimated_resident_bytes: model_bytes.saturating_add(256 * 1024 * 1024),
        estimated_dedicated_vram_bytes: 0,
        estimated_shared_vram_bytes: 0,
        context_tokens: options.context_tokens,
    };
    let cache_config = (
        config.prompt_cache,
        config.cache_ram_mib,
        config.measure_first_token,
        config.intent_schema_mode,
    );
    let mut provider = LlamaServerProvider::new(config);
    let cancel = CancelToken::new();
    let load_started = Instant::now();
    provider.load(&spec, &cancel)?;
    let load_wall = load_started.elapsed();
    let loaded_usage = provider.usage();
    println!("measurement=real-llama-server-inference");
    println!("runtime=llama.cpp");
    println!("runtime_pin={}", jarvis_core::LLAMA_CPP_PIN);
    println!(
        "server_build={}",
        provider.server_build().unwrap_or("unknown")
    );
    println!(
        "platform={}-{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("device=cpu; gpu_layers=0; op_offload=disabled");
    println!(
        "prompt_cache={} cache_ram_mib={} measure_first_token={} schema_mode={:?}",
        cache_config.0, cache_config.1, cache_config.2, cache_config.3
    );
    println!("vram_measurement=not-applicable-cpu-device-none");
    println!("model_bytes={model_bytes}");
    println!("context_capacity={}", spec.context_tokens);
    println!("load_wall_ms={:.3}", load_wall.as_secs_f64() * 1000.0);
    println!(
        "load_provider_ms={:.3}",
        provider.telemetry().load_duration.as_secs_f64() * 1000.0
    );
    println!("loaded_usage={loaded_usage:?}");

    let request = ModelRequest {
        system_prompt: "You are JARVIS Core. Return only one JSON intent. Use type response with a concise text answer when no tool is needed. Never claim to execute tools.".to_string(),
        input: options.prompt,
        language: jarvis_core::Language::English,
        context: Vec::new(),
        tools: Vec::new(),
        max_output_bytes: 4096,
        allow_escalation: false,
    };
    let mut wall_token_rates = Vec::new();
    let mut server_token_rates = Vec::new();
    let mut cpu_percentages = Vec::new();
    for iteration in 0..options.iterations {
        let predicted_before = provider.telemetry().total_predicted_tokens;
        let started = Instant::now();
        let raw = provider.complete(&request, &cancel)?;
        let wall = started.elapsed();
        let intent = parse_model_intent(&raw)?;
        let telemetry = provider.telemetry();
        let predicted_tokens = telemetry.total_predicted_tokens.saturating_sub(predicted_before);
        let wall_rate = predicted_tokens as f64 / wall.as_secs_f64();
        wall_token_rates.push(wall_rate);
        server_token_rates.push(telemetry.last_predicted_tokens_per_second);
        if let Some(cpu) = telemetry.last_cpu_percent {
            cpu_percentages.push(cpu);
        }
        println!(
            "iteration={} wall_ms={:.3} turn_ms={:.3} ttft_ms={} prompt_ms={} predicted_ms={} output_bytes={} output_kind={} prompt_tokens={} cached_tokens={} predicted_tokens={} context_tokens={} server_tokens_per_second={:.3} wall_tokens_per_second={:.3} total_loads={} cpu_percent={} resident_bytes={} peak_resident_bytes={} usage={:?}",
            iteration + 1,
            wall.as_secs_f64() * 1000.0,
            telemetry.last_turn_duration.as_secs_f64() * 1000.0,
            telemetry.last_time_to_first_token.map(|duration| format!("{:.3}", duration.as_secs_f64() * 1000.0)).unwrap_or_else(|| "unknown".to_string()),
            telemetry.last_prompt_duration.map(|duration| format!("{:.3}", duration.as_secs_f64() * 1000.0)).unwrap_or_else(|| "unknown".to_string()),
            telemetry.last_predicted_duration.map(|duration| format!("{:.3}", duration.as_secs_f64() * 1000.0)).unwrap_or_else(|| "unknown".to_string()),
            raw.len(),
            match intent {
                jarvis_core::model::ModelIntent::ToolCall(_) => "tool_call",
                jarvis_core::model::ModelIntent::ScreenTask(_) => "screen_task",
                jarvis_core::model::ModelIntent::Response(_) => "response",
                jarvis_core::model::ModelIntent::Noop(_) => "noop",
                jarvis_core::model::ModelIntent::Escalate(_) => "escalate",
            },
            telemetry.last_prompt_tokens,
            telemetry.last_cached_prompt_tokens,
            predicted_tokens,
            telemetry.last_context_tokens,
            telemetry.last_predicted_tokens_per_second,
            wall_rate,
            telemetry.total_loads,
            telemetry.last_cpu_percent.map(|value| format!("{value:.2}")).unwrap_or_else(|| "unknown".to_string()),
            telemetry.resident_bytes.map(|value| value.to_string()).unwrap_or_else(|| "unknown".to_string()),
            telemetry.peak_resident_bytes.map(|value| value.to_string()).unwrap_or_else(|| "unknown".to_string()),
            provider.usage(),
        );
    }
    println!(
        "mean_server_tokens_per_second={:.3}",
        mean(&server_token_rates)
    );
    println!("mean_wall_tokens_per_second={:.3}", mean(&wall_token_rates));
    println!(
        "mean_cpu_percent={}",
        if cpu_percentages.is_empty() {
            "unknown".to_string()
        } else {
            format!("{:.2}", mean(&cpu_percentages))
        }
    );
    println!("final_telemetry={:?}", provider.telemetry());
    println!("prometheus_metrics={:?}", provider.metrics());
    provider.unload(&cancel)?;
    println!("unloaded=true final_usage={:?}", provider.usage());
    Ok(())
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

fn parse_options() -> Result<Option<Options>> {
    let mut server = None;
    let mut model = None;
    let mut key_file = None;
    let mut port = 9931;
    let mut threads = None;
    let mut context_tokens = 4096;
    let mut iterations = 3;
    let mut prompt = "Reply with a short greeting".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        let value = |args: &mut dyn Iterator<Item = String>| {
            args.next()
                .ok_or_else(|| CoreError::InvalidInput(format!("{argument} needs a value")))
        };
        match argument.as_str() {
            "--server" => server = Some(PathBuf::from(value(&mut args)?)),
            "--model" => model = Some(PathBuf::from(value(&mut args)?)),
            "--key-file" => key_file = Some(PathBuf::from(value(&mut args)?)),
            "--port" => port = value(&mut args)?.parse().map_err(|_| invalid("port"))?,
            "--threads" => {
                threads = Some(value(&mut args)?.parse().map_err(|_| invalid("threads"))?)
            }
            "--context-tokens" => {
                context_tokens = value(&mut args)?
                    .parse()
                    .map_err(|_| invalid("context tokens"))?
            }
            "--iterations" => {
                iterations = value(&mut args)?
                    .parse()
                    .map_err(|_| invalid("iterations"))?
            }
            "--prompt" => prompt = value(&mut args)?,
            "--help" | "-h" => return Ok(None),
            _ => {
                return Err(CoreError::InvalidInput(format!(
                    "Unknown argument '{argument}'"
                )))
            }
        }
    }
    let (Some(server), Some(model), Some(key_file)) = (server, model, key_file) else {
        return Err(CoreError::InvalidInput(
            "--server, --model, and --key-file are required; no downloads are performed"
                .to_string(),
        ));
    };
    if port == 0
        || !(256..=32_768).contains(&context_tokens)
        || !(1..=16).contains(&iterations)
        || threads.is_some_and(|threads| !(1..=256).contains(&threads))
        || prompt.trim().is_empty()
    {
        return Err(CoreError::InvalidInput(
            "Invalid port, threads, context, iterations, or prompt".to_string(),
        ));
    }
    Ok(Some(Options {
        server,
        model,
        key_file,
        port,
        threads,
        context_tokens,
        iterations,
        prompt,
    }))
}

fn invalid(name: &str) -> CoreError {
    CoreError::InvalidInput(format!("Invalid {name}"))
}

fn print_usage() {
    println!("jarvis-inference-bench --server PATH --model PATH --key-file PATH [--port N] [--threads N] [--context-tokens N] [--iterations 1..16] [--prompt TEXT]");
    println!("Uses a real user-supplied llama-server and GGUF on CPU. No downloads, mocks, scripted responses, or GPU telemetry claims.");
}
