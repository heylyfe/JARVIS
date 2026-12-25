mod common;

use std::{
    env,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use common::TestDir;
use jarvis_core::{
    CancelToken, CoreError, IntentSchemaMode, JarvisCore, LlamaServerConfig, LlamaServerProvider,
    MemoryStore, ModelProvider, ModelRequest, ModelRole, ModelSpec, ResourceUsage, Result,
    RouteSource,
};

fn required_path(name: &str) -> Result<PathBuf> {
    env::var_os(name).map(PathBuf::from).ok_or_else(|| {
        CoreError::InvalidInput(format!(
            "{name} must name an existing user-supplied file; this test never downloads assets"
        ))
    })
}

fn env_enabled(name: &str) -> bool {
    env::var(name).is_ok_and(|value| value != "0")
}

fn env_flag(name: &str, default: bool) -> bool {
    match env::var(name) {
        Ok(value) => value != "0",
        Err(env::VarError::NotPresent) => default,
        Err(_) => default,
    }
}

fn env_usize(name: &str, default: usize) -> Result<usize> {
    match env::var(name) {
        Ok(value) => value
            .parse()
            .map_err(|_| CoreError::InvalidInput(format!("{name} must be an integer"))),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(CoreError::InvalidInput(format!("{name}: {error}"))),
    }
}

fn env_schema_mode() -> Result<IntentSchemaMode> {
    match env::var("JARVIS_TEST_SCHEMA_MODE") {
        Ok(value) if value == "legacy" => Ok(IntentSchemaMode::Legacy),
        Ok(value) if value == "gbnf" => Ok(IntentSchemaMode::Gbnf),
        Ok(value) => Err(CoreError::InvalidInput(format!(
            "JARVIS_TEST_SCHEMA_MODE must be legacy or gbnf, not '{value}'"
        ))),
        Err(env::VarError::NotPresent) => Ok(IntentSchemaMode::Gbnf),
        Err(error) => Err(CoreError::InvalidInput(format!(
            "JARVIS_TEST_SCHEMA_MODE: {error}"
        ))),
    }
}

fn port(name: &str, default: u16) -> Result<u16> {
    match env::var(name) {
        Ok(value) => value
            .parse()
            .map_err(|_| CoreError::InvalidInput(format!("{name} must be an integer"))),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(CoreError::InvalidInput(format!("{name}: {error}"))),
    }
}

fn spec(id: &str, role: ModelRole, model_bytes: u64) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        role,
        estimated_resident_bytes: model_bytes.saturating_add(256 * 1024 * 1024),
        estimated_dedicated_vram_bytes: 0,
        estimated_shared_vram_bytes: 0,
        context_tokens: 1024,
    }
}

fn config(server: &Path, model: &Path, key_file: &Path, port: u16) -> Result<LlamaServerConfig> {
    let mut config = LlamaServerConfig::new(
        server.to_path_buf(),
        model.to_path_buf(),
        key_file.to_path_buf(),
        port,
    );
    config.threads = Some(4);
    config.measure_first_token = env_enabled("JARVIS_TEST_MEASURE_TTFT");
    config.prompt_cache = env_flag("JARVIS_TEST_PROMPT_CACHE", true);
    config.cache_ram_mib = env_usize("JARVIS_TEST_CACHE_RAM_MIB", 64)?;
    config.intent_schema_mode = env_schema_mode()?;
    Ok(config)
}

fn direct_request(input: &str) -> ModelRequest {
    ModelRequest {
        system_prompt: "Return only one JSON intent. Use type response with concise text when no tool is needed. Never claim to execute tools.".to_string(),
        input: input.to_string(),
        language: jarvis_core::Language::English,
        context: Vec::new(),
        tools: Vec::new(),
        max_output_bytes: 4096,
        allow_escalation: false,
    }
}

fn print_usage(label: &str, usage: ResourceUsage) {
    println!(
        "{label}: resident={:?} private_resident={:?} shared_resident={:?} virtual={:?}",
        usage.resident_bytes,
        usage.private_resident_bytes,
        usage.shared_resident_bytes,
        usage.virtual_bytes
    );
}

fn print_core_metrics(label: &str, core: &JarvisCore, model_id: &str) {
    let Some(metrics) = core.models().turn_metrics(model_id) else {
        println!("{label}_telemetry unavailable=true");
        return;
    };
    println!(
        "{label}_telemetry turn_ms={:.3} ttft_ms={} prompt_ms={} predicted_ms={} server_tps={} total_loads={} total_requests={} total_repairs={} total_prompt_tokens={} total_cached_tokens={} total_predicted_tokens={}",
        metrics.last_turn_duration.as_secs_f64() * 1000.0,
        metrics
            .last_time_to_first_token
            .map(|duration| format!("{:.3}", duration.as_secs_f64() * 1000.0))
            .unwrap_or_else(|| "unknown".to_string()),
        metrics
            .last_prompt_duration
            .map(|duration| format!("{:.3}", duration.as_secs_f64() * 1000.0))
            .unwrap_or_else(|| "unknown".to_string()),
        metrics
            .last_predicted_duration
            .map(|duration| format!("{:.3}", duration.as_secs_f64() * 1000.0))
            .unwrap_or_else(|| "unknown".to_string()),
        metrics
            .last_predicted_tokens_per_second
            .map(|value| format!("{value:.3}"))
            .unwrap_or_else(|| "unknown".to_string()),
        metrics.total_loads,
        metrics.total_requests,
        metrics.total_repairs,
        metrics.total_prompt_tokens,
        metrics.total_cached_prompt_tokens,
        metrics.total_predicted_tokens
    );
}

#[test]
#[ignore = "requires explicit real llama-server, GGUF, and key-file environment"]
fn real_cpu_core_escalation_timeout_and_unload() -> Result<()> {
    let server = required_path("JARVIS_TEST_LLAMA_SERVER")?;
    let model = required_path("JARVIS_TEST_LLAMA_MODEL")?;
    let key_file = required_path("JARVIS_TEST_API_KEY_FILE")?;
    let primary_port = port("JARVIS_TEST_PRIMARY_PORT", 9941)?;
    let specialist_port = port("JARVIS_TEST_SPECIALIST_PORT", 9942)?;
    assert_ne!(primary_port, specialist_port);
    println!(
        "real_config prompt_cache={} cache_ram_mib={} measure_first_token={} schema_mode={:?}",
        env_flag("JARVIS_TEST_PROMPT_CACHE", true),
        env_usize("JARVIS_TEST_CACHE_RAM_MIB", 64)?,
        env_enabled("JARVIS_TEST_MEASURE_TTFT"),
        env_schema_mode()?
    );
    let model_bytes = std::fs::metadata(&model)
        .map_err(|error| CoreError::InvalidInput(format!("Cannot inspect GGUF: {error}")))?
        .len();

    let mut builder = JarvisCore::builder();
    builder.register_model(
        spec("primary", ModelRole::Core, model_bytes),
        Box::new(LlamaServerProvider::new(config(
            &server,
            &model,
            &key_file,
            primary_port,
        )?)),
    )?;
    builder.register_model(
        spec("specialist", ModelRole::Specialist, model_bytes),
        Box::new(LlamaServerProvider::new(config(
            &server,
            &model,
            &key_file,
            specialist_port,
        )?)),
    )?;
    builder.set_core_model("primary")?;
    builder.set_specialist_model("specialist")?;
    let mut core = builder.build()?;
    let tool_names = core
        .tool_availability()
        .into_iter()
        .map(|tool| tool.definition.name)
        .collect::<Vec<_>>();
    for name in tool_names {
        core.tools_mut().policy_mut().deny_tool(&name);
    }

    let cancel = CancelToken::new();
    let normal_started = Instant::now();
    let normal = core.handle_text("Reply with a short greeting.", &cancel)?;
    assert_eq!(normal.route, RouteSource::Model);
    println!(
        "real_normal: wall_ms={:.3} route={:?} response={:?}",
        normal_started.elapsed().as_secs_f64() * 1000.0,
        normal.route,
        normal.response
    );
    print_usage("real_normal_usage", core.models().usage());
    print_core_metrics("real_normal", &core, "primary");
    assert_eq!(core.status().loaded_models, vec!["primary"]);
    println!(
        "real_primary_load: count={} duration_ms={:.3}",
        core.models().load_count("primary"),
        core.models()
            .load_duration("primary")
            .unwrap_or_default()
            .as_secs_f64()
            * 1000.0
    );

    let escalation_started = Instant::now();
    let escalated = core.handle_text(
        "Escalate this task to the specialist for complex reasoning. Task: answer with a short specialist greeting.",
        &cancel,
    )?;
    println!(
        "real_escalation: wall_ms={:.3} route={:?} response={:?} loaded_after={:?}",
        escalation_started.elapsed().as_secs_f64() * 1000.0,
        escalated.route,
        escalated.response,
        core.status().loaded_models
    );
    assert_eq!(escalated.route, RouteSource::Specialist);
    assert_eq!(core.status().loaded_models, vec!["primary"]);
    assert!(core.status().cleanup_pending_models.is_empty());
    print_usage(
        "real_escalation_usage_after_specialist_unload",
        core.models().usage(),
    );
    print_core_metrics("real_escalation", &core, "specialist");

    let primary = core.handle_text("Reply with a short primary greeting.", &cancel)?;
    assert_eq!(primary.route, RouteSource::Model);
    assert_eq!(core.models().load_count("primary"), 1);
    assert_eq!(core.models().load_count("specialist"), 1);
    assert_eq!(core.status().loaded_models, vec!["primary"]);
    println!(
        "real_return_to_primary: route={:?} response={:?} primary_loads={} specialist_loads={}",
        primary.route,
        primary.response,
        core.models().load_count("primary"),
        core.models().load_count("specialist")
    );
    print_core_metrics("real_return", &core, "primary");

    let unloaded = core.emergency_stop(&CancelToken::new())?;
    assert_eq!(unloaded, vec!["primary"]);
    assert!(core.status().loaded_models.is_empty());
    assert_eq!(core.models().usage().resident_bytes, Some(0));
    println!(
        "real_core_unload: unloaded={unloaded:?} usage={:?}",
        core.models().usage()
    );

    let mut timeout_config = config(&server, &model, &key_file, primary_port)?;
    timeout_config.request_timeout = Duration::from_millis(250);
    let timeout_spec = spec("timeout", ModelRole::Core, model_bytes);
    let mut provider = LlamaServerProvider::new(timeout_config);
    provider.load(&timeout_spec, &cancel)?;
    println!(
        "real_timeout_load: load_ms={:.3} usage={:?}",
        provider.telemetry().load_duration.as_secs_f64() * 1000.0,
        provider.usage()
    );
    let timeout_started = Instant::now();
    let error = match provider.complete(
        &direct_request(
            "Write a detailed multi-part explanation with many sentences and examples.",
        ),
        &cancel,
    ) {
        Ok(output) => {
            return Err(CoreError::Internal(format!(
                "Timeout probe unexpectedly completed: {output}"
            )))
        }
        Err(error) => error,
    };
    assert!(
        matches!(&error, CoreError::Timeout(_)),
        "timeout probe returned an unexpected error: {error}"
    );
    let timeout_wall = timeout_started.elapsed();
    let timeout_message = error.to_string();
    assert!(
        timeout_message.contains("exceeded 250 ms"),
        "timeout message was not clear: {timeout_message}"
    );
    assert!(
        timeout_wall < Duration::from_secs(5),
        "timeout probe took too long: {timeout_wall:?}"
    );
    assert!(!provider.is_loaded());
    assert!(!provider.needs_cleanup());
    assert!(provider.cleanup_error().is_none());
    assert_eq!(provider.usage().resident_bytes, Some(0));
    println!(
        "real_timeout_cleanup: wall_ms={:.3} error={error} is_loaded={} needs_cleanup={} usage={:?}",
        timeout_wall.as_secs_f64() * 1000.0,
        provider.is_loaded(),
        provider.needs_cleanup(),
        provider.usage()
    );
    println!("real_timeout_telemetry: {:?}", provider.telemetry());
    provider.unload(&cancel)?;
    println!("real_timeout_unload: usage={:?}", provider.usage());
    Ok(())
}

#[test]
#[ignore = "requires explicit real llama-server, GGUF, and key-file environment"]
fn real_cpu_three_turn_memory_recall() -> Result<()> {
    let server = required_path("JARVIS_TEST_LLAMA_SERVER")?;
    let model = required_path("JARVIS_TEST_LLAMA_MODEL")?;
    let key_file = required_path("JARVIS_TEST_API_KEY_FILE")?;
    let memory_port = port("JARVIS_TEST_MEMORY_PORT", 9943)?;
    let model_bytes = std::fs::metadata(&model)
        .map_err(|error| CoreError::InvalidInput(format!("Cannot inspect GGUF: {error}")))?
        .len();
    let directory = TestDir::new("real-memory");
    let store = MemoryStore::open(directory.path().join("memory.json"))?;
    let mut builder = JarvisCore::builder().with_memory_store(store);
    builder.register_model(
        spec("memory", ModelRole::Core, model_bytes),
        Box::new(LlamaServerProvider::new(config(
            &server,
            &model,
            &key_file,
            memory_port,
        )?)),
    )?;
    builder.set_core_model("memory")?;
    let mut core = builder.build()?;
    let tool_names = core
        .tool_availability()
        .into_iter()
        .map(|tool| tool.definition.name)
        .collect::<Vec<_>>();
    for name in tool_names {
        core.tools_mut().policy_mut().deny_tool(&name);
    }

    let cancel = CancelToken::new();
    // Since PR #81, memory writes are proposed and need an explicit confirm.
    let pending = core.remember("My favorite color is teal", &cancel)?;
    core.confirm(pending.id(), &cancel)?;
    let entry = core.memory().expect("memory store").entries()[0].clone();
    assert_eq!(entry.id, 1);
    println!("memory_turn=1 operation=remember response={:?}", entry.text);

    let second = core.handle_text("What is two plus two?", &cancel)?;
    assert_eq!(second.route, RouteSource::Model);
    println!("memory_turn=2 response={:?}", second.response);

    let third = core.handle_text("What is my favorite color?", &cancel)?;
    assert_eq!(third.route, RouteSource::Model);
    assert!(
        third.response.to_lowercase().contains("teal"),
        "turn 3 did not recall the turn-1 fact: {:?}",
        third.response
    );
    assert_eq!(core.models().load_count("memory"), 1);
    assert_eq!(core.status().memory_entries, 1);
    println!(
        "memory_turn=3 response={:?} primary_loads={}",
        third.response,
        core.models().load_count("memory")
    );
    print_core_metrics("memory_turn_3", &core, "memory");

    let unloaded = core.emergency_stop(&CancelToken::new())?;
    assert_eq!(unloaded, vec!["memory"]);
    assert!(core.status().loaded_models.is_empty());
    Ok(())
}
