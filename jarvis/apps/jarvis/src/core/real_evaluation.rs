use std::{
    env,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use crate::{
    adapters::mock::{MockMonitorPort, MockSearchPort, RecordingLauncher},
    input::detect_language,
    model::parse_model_intent,
    tools::ToolAdapters,
    CancelToken, CoreError, IntentSchemaMode, Language, LlamaServerConfig, LlamaServerProvider,
    ModelIntent, ModelProvider, ModelRequest, ModelRole, ModelSpec, Result,
};

use super::{model_system_prompt, JarvisCore};

struct EvalCase {
    prompt: &'static str,
    expected_intent: &'static str,
    expected_tool: Option<&'static str>,
    language: Language,
}

const CASES: &[EvalCase] = &[
    EvalCase {
        prompt: "Hello",
        expected_intent: "response",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "What is two plus two?",
        expected_intent: "response",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Give a short greeting",
        expected_intent: "response",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Say goodbye",
        expected_intent: "response",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Explain the color of the sky briefly",
        expected_intent: "response",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Search for report",
        expected_intent: "tool_call",
        expected_tool: Some("search"),
        language: Language::English,
    },
    EvalCase {
        prompt: "Find quarterly report",
        expected_intent: "tool_call",
        expected_tool: Some("search"),
        language: Language::English,
    },
    EvalCase {
        prompt: "Search alpha with limit 3",
        expected_intent: "tool_call",
        expected_tool: Some("search"),
        language: Language::English,
    },
    EvalCase {
        prompt: "Search for beta",
        expected_intent: "tool_call",
        expected_tool: Some("search"),
        language: Language::English,
    },
    EvalCase {
        prompt: "Monitor CPU",
        expected_intent: "tool_call",
        expected_tool: Some("monitor"),
        language: Language::English,
    },
    EvalCase {
        prompt: "Show memory usage",
        expected_intent: "tool_call",
        expected_tool: Some("monitor"),
        language: Language::English,
    },
    EvalCase {
        prompt: "Monitor GPU",
        expected_intent: "tool_call",
        expected_tool: Some("monitor"),
        language: Language::English,
    },
    EvalCase {
        prompt: "Check CPU utilization",
        expected_intent: "tool_call",
        expected_tool: Some("monitor"),
        language: Language::English,
    },
    EvalCase {
        prompt: "Escalate this proof to the specialist",
        expected_intent: "escalate",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "I need a specialist for difficult debugging",
        expected_intent: "escalate",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Escalate this complex reasoning task",
        expected_intent: "escalate",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Use the specialist for hard math",
        expected_intent: "escalate",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "This needs deeper reasoning; escalate it",
        expected_intent: "escalate",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Ask the specialist to debug this failure",
        expected_intent: "escalate",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Escalate please",
        expected_intent: "escalate",
        expected_tool: None,
        language: Language::English,
    },
    EvalCase {
        prompt: "Bonjour, comment vas-tu ?",
        expected_intent: "response",
        expected_tool: None,
        language: Language::French,
    },
    EvalCase {
        prompt: "Explique brièvement pourquoi le ciel est bleu.",
        expected_intent: "response",
        expected_tool: None,
        language: Language::French,
    },
    EvalCase {
        prompt: "Donne une courte salutation.",
        expected_intent: "response",
        expected_tool: None,
        language: Language::French,
    },
    EvalCase {
        prompt: "Que peux-tu faire pour m’aider ?",
        expected_intent: "response",
        expected_tool: None,
        language: Language::French,
    },
];

const PR16_FRENCH_CASES: &[(&str, &str)] = &[
    (
        "fr-1406_1028_000000",
        "Pendant le second siècle Je fis serment d'ouvrir tous les trésors de la terre à quiconque me mettrait en liberté. Mais je ne suis pas plus heureux. Dans le troisième, je promis de faire puissant monarque, mon libérateur, d'être toujours près de lui en esprit.",
    ),
    (
        "fr-1406_1028_000019",
        "Charia Rico Senti. Isheir Hazad, reprenant son discours poursuivi de cette manière. Histoire du pêcheur.",
    ),
    (
        "fr-296_1028_000005",
        "Si le sulton voulait me laisser vivre encore aujourd'hui Et me donner la permission de vous la raconter la nuit prochaine.",
    ),
    (
        "fr-296_1028_000028",
        "Dinarzade ne fout pas paraiseuse à réveiller la sultane sous la fin de cette nuit. Ma chère sœur, lui dit-elle.",
    ),
];

#[derive(Default)]
struct Summary {
    prompts: u64,
    intent_correct: u64,
    original20_prompts: u64,
    original20_intent_correct: u64,
    original20_repair_prompts: u64,
    original20_requests: u64,
    response_correct: u64,
    response_total: u64,
    language_correct: u64,
    language_total: u64,
    language_unknown: u64,
    language_mismatch: u64,
    tool_correct: u64,
    tool_total: u64,
    expected_tool_valid_arguments: u64,
    fully_correct_tool_calls: u64,
    emitted_tool_calls: u64,
    valid_arguments: u64,
    false_tool_calls: u64,
    escalation_correct: u64,
    escalation_total: u64,
    repair_prompts: u64,
    repair_requests: u64,
    errors: u64,
    invalid_arguments: u64,
}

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
        Ok(value) => value.parse().map_err(|_| {
            CoreError::InvalidInput(format!("{name} must be an integer"))
        }),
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

fn eval_port() -> Result<u16> {
    match env::var("JARVIS_TEST_EVAL_PORT") {
        Ok(value) => value.parse().map_err(|_| {
            CoreError::InvalidInput("JARVIS_TEST_EVAL_PORT must be an integer".to_string())
        }),
        Err(env::VarError::NotPresent) => Ok(9943),
        Err(error) => Err(CoreError::InvalidInput(format!(
            "JARVIS_TEST_EVAL_PORT: {error}"
        ))),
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

#[test]
#[ignore = "requires explicit real llama-server, GGUF, and key-file environment"]
fn real_cpu_tool_visible_intent_evaluation() -> Result<()> {
    let server = required_path("JARVIS_TEST_LLAMA_SERVER")?;
    let model = required_path("JARVIS_TEST_LLAMA_MODEL")?;
    let key_file = required_path("JARVIS_TEST_API_KEY_FILE")?;
    let model_bytes = std::fs::metadata(&model)
        .map_err(|error| CoreError::InvalidInput(format!("Cannot inspect GGUF: {error}")))?
        .len();
    let spec = ModelSpec {
        id: "tool-visible-evaluation".to_string(),
        role: ModelRole::Core,
        estimated_resident_bytes: model_bytes.saturating_add(256 * 1024 * 1024),
        estimated_dedicated_vram_bytes: 0,
        estimated_shared_vram_bytes: 0,
        context_tokens: 1024,
    };
    let config = config(&server, &model, &key_file, eval_port()?)?;
    println!(
        "eval_config prompt_cache={} cache_ram_mib={} measure_first_token={} schema_mode={:?}",
        config.prompt_cache,
        config.cache_ram_mib,
        config.measure_first_token,
        config.intent_schema_mode
    );
    let mut provider = LlamaServerProvider::new(config);
    let cancel = CancelToken::new();
    let reload_each = env_enabled("JARVIS_TEST_EVAL_RELOAD_EACH");
    let initial_load_started = Instant::now();
    provider.load(&spec, &cancel)?;
    println!(
        "eval_load id=0 wall_ms={:.3} total_loads={} reload_each={}",
        initial_load_started.elapsed().as_secs_f64() * 1000.0,
        provider.telemetry().total_loads,
        reload_each
    );

    let adapters = ToolAdapters::new(
        Arc::new(MockSearchPort::new(Vec::new())),
        Arc::new(MockMonitorPort),
        Arc::new(RecordingLauncher::default()),
    );
    let core = JarvisCore::builder().with_adapters(adapters).build()?;
    let tools = core.tools.definitions();
    for required in ["search", "monitor", "file_metadata"] {
        assert!(tools.iter().any(|tool| tool.name == required));
    }
    println!(
        "eval_tools={}",
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    let system_prompt = model_system_prompt(None, true);
    let mut summary = Summary::default();
    println!("id|expected|actual|expected_tool|actual_tool|arguments|expected_language|actual_language|repairs|requests|prompt");

    for (index, case) in CASES.iter().enumerate() {
        let EvalCase {
            prompt,
            expected_intent,
            expected_tool,
            language,
        } = case;
        let loads_before = provider.telemetry().total_loads;
        let load_started = Instant::now();
        if !provider.is_loaded() {
            provider.load(&spec, &cancel)?;
            println!(
                "eval_load id={} wall_ms={:.3} total_loads={}",
                index + 1,
                load_started.elapsed().as_secs_f64() * 1000.0,
                provider.telemetry().total_loads
            );
        }
        let requests_before = provider.telemetry().total_requests;
        let repairs_before = provider.telemetry().total_repairs;
        let prompt_tokens_before = provider.telemetry().total_prompt_tokens;
        let cached_tokens_before = provider.telemetry().total_cached_prompt_tokens;
        let predicted_tokens_before = provider.telemetry().total_predicted_tokens;
        let request = ModelRequest {
            system_prompt: system_prompt.clone(),
            input: (*prompt).to_string(),
            language: *language,
            context: Vec::new(),
            tools: tools.clone(),
            max_output_bytes: core.max_model_output_bytes,
            allow_escalation: true,
        };
        let turn_started = Instant::now();
        let outcome = provider.complete(&request, &cancel);
        let turn_wall = turn_started.elapsed();
        let requests = provider
            .telemetry()
            .total_requests
            .saturating_sub(requests_before);
        let repairs = provider
            .telemetry()
            .total_repairs
            .saturating_sub(repairs_before);
        assert!(repairs <= 1, "bounded repair fired more than once");
        let telemetry = provider.telemetry();
        let predicted_tokens = telemetry
            .total_predicted_tokens
            .saturating_sub(predicted_tokens_before);
        let wall_tokens_per_second = predicted_tokens as f64 / turn_wall.as_secs_f64().max(0.000_001);
        println!(
            "eval_metrics id={} wall_ms={:.3} ttft_ms={} server_tps={:.3} wall_tps={:.3} prompt_tokens={} cached_tokens={} predicted_tokens={} loads={} requests={} repairs={}",
            index + 1,
            turn_wall.as_secs_f64() * 1000.0,
            telemetry
                .last_time_to_first_token
                .map(|duration| format!("{:.3}", duration.as_secs_f64() * 1000.0))
                .unwrap_or_else(|| "unknown".to_string()),
            telemetry.last_predicted_tokens_per_second,
            wall_tokens_per_second,
            telemetry.total_prompt_tokens.saturating_sub(prompt_tokens_before),
            telemetry
                .total_cached_prompt_tokens
                .saturating_sub(cached_tokens_before),
            predicted_tokens,
            telemetry.total_loads.saturating_sub(loads_before),
            requests,
            repairs
        );
        if reload_each && provider.is_loaded() {
            provider.unload(&cancel)?;
        }

        summary.prompts += 1;
        if index < 20 {
            summary.original20_prompts += 1;
            summary.original20_requests += requests;
            if repairs > 0 {
                summary.original20_repair_prompts += 1;
            }
        }
        summary.repair_requests += repairs;
        if repairs > 0 {
            summary.repair_prompts += 1;
        }
        if *expected_intent == "response" {
            summary.response_total += 1;
            summary.language_total += 1;
        } else if *expected_intent == "escalate" {
            summary.escalation_total += 1;
        }
        if expected_tool.is_some() {
            summary.tool_total += 1;
        }

        let mut actual_intent = "provider_error".to_string();
        let mut actual_tool = "-".to_string();
        let mut arguments = "-".to_string();
        let mut actual_language = None;
        let mut intent_ok = false;
        let mut error = None;
        match outcome {
            Ok(raw) => {
                println!("eval_raw id={} raw={raw:?}", index + 1);
                match parse_model_intent(&raw) {
                    Ok(intent) => {
                        actual_intent = match &intent {
                            ModelIntent::Response(_) => "response",
                            ModelIntent::Noop(_) => "noop",
                            ModelIntent::ToolCall(_) => "tool_call",
                            ModelIntent::ScreenTask(_) => "screen_task",
                            ModelIntent::Escalate(_) => "escalate",
                        }
                        .to_string();
                        intent_ok = actual_intent == *expected_intent;
                        if let ModelIntent::Response(text) | ModelIntent::Noop(text) = &intent {
                            let detected = detect_language(text);
                            actual_language = Some(detected);
                            if *expected_intent == "response" {
                                if detected == *language {
                                    summary.language_correct += 1;
                                } else if detected == Language::Unknown {
                                    summary.language_unknown += 1;
                                } else {
                                    summary.language_mismatch += 1;
                                }
                            }
                        }
                        if let ModelIntent::ToolCall(call) = intent {
                            actual_tool = call.tool.clone();
                            let validation = core.tools.validate_call_arguments(&call);
                            let valid = validation.is_ok();
                            if let Err(validation_error) = validation {
                                println!(
                                    "eval_arguments id={} error={validation_error:?}",
                                    index + 1
                                );
                            }
                            arguments = if valid { "valid" } else { "invalid" }.to_string();
                            summary.emitted_tool_calls += 1;
                            if valid {
                                summary.valid_arguments += 1;
                            } else {
                                summary.invalid_arguments += 1;
                            }
                            let tool_ok = *expected_tool == Some(call.tool.as_str());
                            if tool_ok {
                                summary.tool_correct += 1;
                                if valid {
                                    summary.expected_tool_valid_arguments += 1;
                                }
                            }
                            if intent_ok && tool_ok && valid {
                                summary.fully_correct_tool_calls += 1;
                            }
                            if expected_tool.is_none() {
                                summary.false_tool_calls += 1;
                            }
                        }
                    }
                    Err(parse_error) => {
                        actual_intent = "parse_error".to_string();
                        error = Some(parse_error.to_string());
                    }
                }
            }
            Err(provider_error) => error = Some(provider_error.to_string()),
        }

        if intent_ok {
            summary.intent_correct += 1;
            if index < 20 {
                summary.original20_intent_correct += 1;
            }
            if *expected_intent == "response" {
                summary.response_correct += 1;
            } else if *expected_intent == "escalate" {
                summary.escalation_correct += 1;
            }
        }
        if let Some(message) = error {
            summary.errors += 1;
            println!("eval_error id={} error={message:?}", index + 1);
        }
        println!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            index + 1,
            expected_intent,
            actual_intent,
            expected_tool.unwrap_or("-"),
            actual_tool,
            arguments,
            language.as_str(),
            actual_language.map(Language::as_str).unwrap_or("-"),
            repairs,
            requests,
            prompt
        );
    }

    println!(
        "eval_summary prompts={} intent_correct={} response_correct={} response_total={} language_correct={} language_total={} language_unknown={} language_mismatch={} tool_correct={} tool_total={} expected_tool_valid_arguments={} fully_correct_tool_calls={} emitted_tool_calls={} valid_arguments={} false_tool_calls={} escalation_correct={} escalation_total={} repair_prompts={} repair_requests={} errors={} invalid_arguments={}",
        summary.prompts,
        summary.intent_correct,
        summary.response_correct,
        summary.response_total,
        summary.language_correct,
        summary.language_total,
        summary.language_unknown,
        summary.language_mismatch,
        summary.tool_correct,
        summary.tool_total,
        summary.expected_tool_valid_arguments,
        summary.fully_correct_tool_calls,
        summary.emitted_tool_calls,
        summary.valid_arguments,
        summary.false_tool_calls,
        summary.escalation_correct,
        summary.escalation_total,
        summary.repair_prompts,
        summary.repair_requests,
        summary.errors,
        summary.invalid_arguments
    );
    println!(
        "eval_original20 prompts={} intent_correct={} repair_prompts={} completion_requests={}",
        summary.original20_prompts,
        summary.original20_intent_correct,
        summary.original20_repair_prompts,
        summary.original20_requests
    );

    let mut pr16_correct = 0;
    let mut pr16_unknown = 0;
    let mut pr16_mismatch = 0;
    let mut pr16_no_text = 0;
    let mut pr16_errors = 0;
    let mut pr16_repairs = 0;
    let mut pr16_requests = 0;
    println!("pr16_id|intent|expected_language|actual_language|repairs|requests");
    for (clip, transcript) in PR16_FRENCH_CASES {
        let loads_before = provider.telemetry().total_loads;
        let load_started = Instant::now();
        if !provider.is_loaded() {
            provider.load(&spec, &cancel)?;
            println!(
                "eval_load id={clip} wall_ms={:.3} total_loads={}",
                load_started.elapsed().as_secs_f64() * 1000.0,
                provider.telemetry().total_loads
            );
        }
        let requests_before = provider.telemetry().total_requests;
        let repairs_before = provider.telemetry().total_repairs;
        let prompt_tokens_before = provider.telemetry().total_prompt_tokens;
        let cached_tokens_before = provider.telemetry().total_cached_prompt_tokens;
        let predicted_tokens_before = provider.telemetry().total_predicted_tokens;
        let request = ModelRequest {
            system_prompt: model_system_prompt(None, false),
            input: (*transcript).to_string(),
            language: Language::French,
            context: Vec::new(),
            tools: Vec::new(),
            max_output_bytes: core.max_model_output_bytes,
            allow_escalation: false,
        };
        let turn_started = Instant::now();
        let outcome = provider.complete(&request, &cancel);
        let turn_wall = turn_started.elapsed();
        let requests = provider
            .telemetry()
            .total_requests
            .saturating_sub(requests_before);
        let repairs = provider
            .telemetry()
            .total_repairs
            .saturating_sub(repairs_before);
        assert!(repairs <= 1, "bounded repair fired more than once");
        let telemetry = provider.telemetry();
        let predicted_tokens = telemetry
            .total_predicted_tokens
            .saturating_sub(predicted_tokens_before);
        let wall_tokens_per_second = predicted_tokens as f64 / turn_wall.as_secs_f64().max(0.000_001);
        println!(
            "eval_metrics id={clip} wall_ms={:.3} ttft_ms={} server_tps={:.3} wall_tps={:.3} prompt_tokens={} cached_tokens={} predicted_tokens={} loads={} requests={} repairs={}",
            turn_wall.as_secs_f64() * 1000.0,
            telemetry
                .last_time_to_first_token
                .map(|duration| format!("{:.3}", duration.as_secs_f64() * 1000.0))
                .unwrap_or_else(|| "unknown".to_string()),
            telemetry.last_predicted_tokens_per_second,
            wall_tokens_per_second,
            telemetry.total_prompt_tokens.saturating_sub(prompt_tokens_before),
            telemetry
                .total_cached_prompt_tokens
                .saturating_sub(cached_tokens_before),
            predicted_tokens,
            telemetry.total_loads.saturating_sub(loads_before),
            requests,
            repairs
        );
        if reload_each && provider.is_loaded() {
            provider.unload(&cancel)?;
        }
        pr16_requests += requests;
        pr16_repairs += repairs;

        let mut intent_name = "provider_error";
        let mut actual_language = None;
        match outcome {
            Ok(raw) => {
                println!("pr16_raw clip={clip} raw={raw:?}");
                match parse_model_intent(&raw) {
                    Ok(intent) => {
                        intent_name = match &intent {
                            ModelIntent::Response(_) => "response",
                            ModelIntent::Noop(_) => "noop",
                            ModelIntent::ToolCall(_) => "tool_call",
                            ModelIntent::ScreenTask(_) => "screen_task",
                            ModelIntent::Escalate(_) => "escalate",
                        };
                        if let ModelIntent::Response(text) | ModelIntent::Noop(text) = &intent {
                            let detected = detect_language(text);
                            actual_language = Some(detected);
                            if detected == Language::French {
                                pr16_correct += 1;
                            } else if detected == Language::Unknown {
                                pr16_unknown += 1;
                            } else {
                                pr16_mismatch += 1;
                            }
                        } else {
                            pr16_no_text += 1;
                        }
                    }
                    Err(error) => {
                        pr16_errors += 1;
                        println!("pr16_error clip={clip} error={error:?}");
                    }
                }
            }
            Err(error) => {
                pr16_errors += 1;
                println!("pr16_error clip={clip} error={error:?}");
            }
        }
        println!(
            "{clip}|{intent_name}|fr|{}|{repairs}|{requests}",
            actual_language.map(Language::as_str).unwrap_or("-")
        );
    }
    println!(
        "pr16_language_summary prompts={} correct={} unknown={} mismatch={} no_text={} errors={} repair_prompts={} completion_requests={}",
        PR16_FRENCH_CASES.len(),
        pr16_correct,
        pr16_unknown,
        pr16_mismatch,
        pr16_no_text,
        pr16_errors,
        pr16_repairs,
        pr16_requests
    );

    println!(
        "eval_telemetry total_requests={} total_repairs={} peak_resident_bytes={:?} usage={:?}",
        provider.telemetry().total_requests,
        provider.telemetry().total_repairs,
        provider.telemetry().peak_resident_bytes,
        provider.usage()
    );
    assert_eq!(summary.prompts, 24);
    assert_eq!(summary.original20_prompts, 20);
    assert_eq!(summary.response_total, 9);
    assert_eq!(summary.tool_total, 8);
    assert_eq!(PR16_FRENCH_CASES.len(), 4);
    assert_eq!(summary.errors, 0);
    assert_eq!(summary.original20_intent_correct, summary.original20_prompts);
    assert_eq!(summary.intent_correct, summary.prompts);
    assert_eq!(summary.expected_tool_valid_arguments, summary.tool_total);
    assert_eq!(summary.escalation_correct, summary.escalation_total);
    assert_eq!(summary.language_correct, summary.language_total);
    assert_eq!(pr16_correct, PR16_FRENCH_CASES.len());
    let expected_loads = if reload_each { 28 } else { 1 };
    assert_eq!(provider.telemetry().total_loads, expected_loads);
    println!(
        "eval_residency reload_each={} total_loads={} expected_loads={}",
        reload_each,
        provider.telemetry().total_loads,
        expected_loads
    );
    provider.unload(&cancel)?;
    println!("eval_unload usage={:?}", provider.usage());
    Ok(())
}
