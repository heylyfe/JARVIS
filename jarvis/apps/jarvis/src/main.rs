use std::{
    error::Error,
    fs,
    io::{self, BufRead, Write},
    path::PathBuf,
    sync::Arc,
};

use jarvis_core::macros::LocalMacros;
use jarvis_core::tools::ToolAdapters;
use jarvis_core::{
    adapters::{
        mock::{MockDailyPort, MockMonitorPort, MockSearchPort, RecordingLauncher},
        SearchResult,
    },
    model::mock::ScriptedProvider,
    ActionJournal, CancelSource, CoreError, EchoControl, ForegroundClass, FullAccessSettings,
    IntentSchemaMode, JarvisBuilder, JarvisCore, LlamaServerConfig, LlamaServerProvider, LocalDaily,
    LocalVault, MemoryStore, ModelRole, ModelSpec, PendingAction, PermissionPolicy, ResourcePolicy,
    ResourceSample, Result,
    TurnResult,
};

#[derive(Default)]
struct Options {
    roots: Vec<PathBuf>,
    demo: bool,
    enable_write: bool,
    enable_launch: bool,
    once: Option<String>,
    llama: Option<LlamaOptions>,
    specialist_llama: Option<LlamaOptions>,
    memory_file: Option<PathBuf>,
    full_access_settings: Option<PathBuf>,
    action_log: Option<PathBuf>,
    vault_root: Option<PathBuf>,
    vault_settings: Option<PathBuf>,
    echo_executable: Option<PathBuf>,
    resident_budget_bytes: Option<u64>,
}

struct LlamaOptions {
    configured: bool,
    server_binary: Option<PathBuf>,
    model_path: Option<PathBuf>,
    api_key_file: Option<PathBuf>,
    port: u16,
    threads: Option<usize>,
    context_tokens: usize,
    prompt_cache: bool,
    cache_ram_mib: usize,
    intent_schema_mode: IntentSchemaMode,
}

impl Default for LlamaOptions {
    fn default() -> Self {
        Self {
            configured: false,
            server_binary: None,
            model_path: None,
            api_key_file: None,
            port: 9931,
            threads: None,
            context_tokens: 4096,
            prompt_cache: true,
            cache_ram_mib: 64,
            intent_schema_mode: IntentSchemaMode::Gbnf,
        }
    }
}

impl LlamaOptions {
    fn specialist() -> Self {
        Self {
            port: 9932,
            ..Self::default()
        }
    }

    fn any_configured(&self) -> bool {
        self.configured
    }

    fn validate(&self, specialist: bool) -> Result<()> {
        if !self.any_configured() {
            return Ok(());
        }
        if self.server_binary.is_none() || self.model_path.is_none() || self.api_key_file.is_none()
        {
            let message = if specialist {
                "Specialist inference requires --specialist-llama-server, --specialist-llama-model, and --specialist-api-key-file together"
            } else {
                "Real inference requires --llama-server, --llama-model, and --api-key-file together"
            };
            return Err(CoreError::InvalidInput(message.to_string()));
        }
        if self.port == 0 || !(256..=32_768).contains(&self.context_tokens) {
            return Err(CoreError::InvalidInput(
                "Port must be non-zero and context must be between 256 and 32768 tokens"
                    .to_string(),
            ));
        }
        if !(1..=1024).contains(&self.cache_ram_mib) {
            return Err(CoreError::InvalidInput(
                "Prompt-cache RAM must be between 1 and 1024 MiB".to_string(),
            ));
        }
        Ok(())
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(2);
    }
}

fn run() -> std::result::Result<(), Box<dyn Error>> {
    let Some(options) = parse_options()? else {
        print_usage();
        return Ok(());
    };
    let mut policy = PermissionPolicy::default();
    for root in &options.roots {
        policy.allow_root(root.clone());
    }
    if options.demo || options.enable_write {
        policy.set_write_enabled(true);
    }
    if options.demo || options.enable_launch {
        policy.set_launch_enabled(true);
    }
    let mut adapters = if options.demo {
        ToolAdapters::new(
            Arc::new(MockSearchPort::new(vec![SearchResult {
                id: "synthetic:report".to_string(),
                title: "Synthetic quarterly report".to_string(),
                subtitle: "Mock Search result; no file exists".to_string(),
                path: None,
                synthetic: true,
            }])),
            Arc::new(MockMonitorPort),
            Arc::new(RecordingLauncher::default()),
        )
    } else {
        ToolAdapters::default()
    };
    adapters = if options.demo {
        adapters.with_daily(Arc::new(MockDailyPort))
    } else {
        adapters.with_daily(Arc::new(LocalDaily::for_user()))
    };
    if let Some(root) = options.vault_root.as_ref() {
        adapters = adapters.with_vault(Arc::new(LocalVault::from_settings(
            root,
            options.vault_settings.as_deref(),
        )?));
    }
    if let Some(echo) = EchoControl::from_environment(options.echo_executable.clone())? {
        adapters = adapters.with_echo(Arc::new(echo));
    }
    if let Some(macros) = LocalMacros::for_user().filter(|_| !options.demo) {
        adapters = adapters.with_macros(Arc::new(macros));
    }
    let mut builder = JarvisCore::builder()
        .with_policy(policy)
        .with_adapters(adapters);
    if let Some(resident_bytes) = options.resident_budget_bytes {
        builder = builder.with_resource_policy(
            ResourcePolicy::default().with_resident_budget_bytes(resident_bytes),
        );
    }
    if options.demo && options.llama.is_none() && options.specialist_llama.is_none() {
        let (provider, _) = ScriptedProvider::new(vec![
            "{\"type\":\"tool_call\",\"tool\":\"search\",\"arguments\":{\"query\":\"report\",\"limit\":3}}".to_string(),
            "{\"type\":\"response\",\"text\":\"This is a scripted model response. No inference engine is connected.\"}".to_string(),
        ]);
        builder.register_model(
            ModelSpec {
                id: "scripted-demo".to_string(),
                role: ModelRole::Core,
                estimated_resident_bytes: 1024 * 1024,
                estimated_dedicated_vram_bytes: 0,
                estimated_shared_vram_bytes: 0,
                context_tokens: 2048,
            },
            Box::new(provider),
        )?;
        builder.set_core_model("scripted-demo")?;
    }
    if let Some(llama) = options.llama.as_ref() {
        register_llama_model(&mut builder, llama, "llama-server-cpu", ModelRole::Core)?;
        builder.set_core_model("llama-server-cpu")?;
    }
    if let Some(specialist) = options.specialist_llama.as_ref() {
        register_llama_model(
            &mut builder,
            specialist,
            "llama-server-specialist-cpu",
            ModelRole::Specialist,
        )?;
        builder.set_specialist_model("llama-server-specialist-cpu")?;
    }
    if let Some(path) = options.memory_file.as_ref() {
        builder = builder.with_memory_store(MemoryStore::open(path)?);
    }
    match (
        options.full_access_settings.as_ref(),
        options.action_log.as_ref(),
    ) {
        (Some(settings), Some(log)) => {
            builder = builder
                .with_full_access_settings(FullAccessSettings::open(settings)?)
                .with_action_journal(ActionJournal::open(log)?);
        }
        (None, None) => {}
        _ => {
            return Err(Box::new(CoreError::InvalidInput(
                "--full-access-settings and --action-log must be supplied together".to_string(),
            )))
        }
    }
    let real_model = options.llama.is_some() || options.specialist_llama.is_some();
    let mut core = builder.build()?;
    if let Some(input) = options.once {
        let cancel = CancelSource::new();
        match core.handle_text(&input, &cancel.token()) {
            Ok(turn) => print_turn(&turn),
            Err(error) => return Err(Box::new(error)),
        }
        return Ok(());
    }
    run_interactive(&mut core, options.demo, real_model)
}

fn register_llama_model(
    builder: &mut JarvisBuilder,
    options: &LlamaOptions,
    id: &str,
    role: ModelRole,
) -> Result<()> {
    let model_path = options.model_path.as_ref().expect("validated model path");
    let model_bytes = fs::metadata(model_path)
        .map_err(|error| CoreError::InvalidInput(format!("Cannot inspect GGUF model: {error}")))?
        .len();
    let mut config = LlamaServerConfig::new(
        options
            .server_binary
            .clone()
            .expect("validated server path"),
        model_path.clone(),
        options
            .api_key_file
            .clone()
            .expect("validated key path"),
        options.port,
    );
    config.threads = options.threads;
    config.prompt_cache = options.prompt_cache;
    config.cache_ram_mib = options.cache_ram_mib;
    config.intent_schema_mode = options.intent_schema_mode;
    builder.register_model(
        ModelSpec {
            id: id.to_string(),
            role,
            estimated_resident_bytes: model_bytes.saturating_add(256 * 1024 * 1024),
            estimated_dedicated_vram_bytes: 0,
            estimated_shared_vram_bytes: 0,
            context_tokens: options.context_tokens,
        },
        Box::new(LlamaServerProvider::new(config)),
    )
}

fn run_interactive(
    core: &mut JarvisCore,
    demo: bool,
    real_model: bool,
) -> std::result::Result<(), Box<dyn Error>> {
    println!(
        "JARVIS Core prototype; synthetic adapters: {demo}; scripted model: {}; real CPU inference: {real_model}",
        demo && !real_model
    );
    println!("Enter text or :help. Path tools require explicit --allow-root roots.");
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let mut cancel = CancelSource::new();
    loop {
        print!("> ");
        io::stdout().flush()?;
        let Some(line) = lines.next() else {
            break;
        };
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if matches!(trimmed, ":quit" | ":exit") {
            break;
        }
        if trimmed == ":help" {
            println!(":status | :tools | :actions | :memories | :remember <text> | :forget <id>");
            println!(":confirm <id> | :deny <id> | :settings full-access on|off|status | :undo");
            println!(":normal | :gaming | :pressure | :standby | :stop | :quit");
            println!("Safe-mode changes require an explicit yes; :actions shows the last 20.");
            println!("ask my vault <text> searches notes read-only; what do you know about <topic> answers with sources.");
            println!("remember this <fact> and forget that always require confirmation, even in Full Access.");
            println!("morning brief reads Daily events/alarms and vault #today notes without writing.");
            println!("screen task <text> asks Echo after confirmation; start echo never runs without confirmation.");
            continue;
        }
        if matches!(trimmed, ":actions" | ":log") {
            println!("{}", core.action_log());
            continue;
        }
        if trimmed == ":undo" {
            match core.undo_last_action(&cancel.token()) {
                Ok(turn) => print_turn(&turn),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            continue;
        }
        if trimmed == ":settings full-access status" {
            let disclaimer = core.full_access_settings().disclaimer();
            println!(
                "full_access={} disclaimer_version={} disclaimer_changed={}",
                core.full_access_enabled(),
                disclaimer.version,
                disclaimer.changed
            );
            if let Some(acceptance) = core.full_access_settings().acceptance() {
                println!(
                    "accepted_date={} accepted_version={}",
                    acceptance.accepted_date_utc, acceptance.disclaimer_version
                );
            }
            println!("action_log={:?}", core.action_journal().path());
            continue;
        }
        if trimmed == ":settings full-access on" {
            match core.request_full_access(&cancel.token()) {
                Ok(turn) => print_turn(&turn),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            continue;
        }
        if matches!(
            trimmed,
            ":settings full-access off" | ":stop-full-access"
        ) {
            match core.stop_full_access() {
                Ok(turn) => print_turn(&turn),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            continue;
        }
        if trimmed == ":status" {
            println!("{:#?}", core.status());
            continue;
        }
        if trimmed == ":tools" {
            for tool in core.tool_availability() {
                match tool.unavailable_reason {
                    Some(reason) => println!("{} unavailable: {reason}", tool.definition.name),
                    None => println!("{} available", tool.definition.name),
                }
            }
            continue;
        }
        if trimmed == ":memories" {
            match core.memory() {
                Some(memory) => {
                    for entry in memory.entries() {
                        println!("{} {} {}", entry.id, entry.created_unix_ms, entry.text);
                    }
                }
                None => eprintln!("Persistent memory is disabled; pass --memory-file to opt in"),
            }
            continue;
        }
        if matches!(trimmed, ":remember" | ":forget") {
            eprintln!("error [invalid_input]: :remember needs text and :forget needs a numeric ID");
            continue;
        }
        if let Some(text) = trimmed.strip_prefix(":remember ") {
            match core.remember(text, &cancel.token()) {
                Ok(pending) => print_pending(&pending),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            continue;
        }
        if let Some(id) = trimmed.strip_prefix(":forget ") {
            match id.trim().parse::<u64>() {
                Ok(id) => match core.forget(id, &cancel.token()) {
                    Ok(pending) => print_pending(&pending),
                    Err(error) => eprintln!("error [{}]: {error}", error.category()),
                },
                Err(_) => eprintln!("error [invalid_input]: :forget needs a numeric memory ID"),
            }
            continue;
        }
        if let Some(id) = trimmed.strip_prefix(":confirm ") {
            match core.confirm(id.trim(), &cancel.token()) {
                Ok(turn) => print_turn(&turn),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            continue;
        }
        if let Some(id) = trimmed.strip_prefix(":deny ") {
            match core.deny(id.trim()) {
                Ok(turn) => print_turn(&turn),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            continue;
        }
        if matches!(trimmed, ":normal" | ":gaming" | ":pressure") {
            let sample = ResourceSample {
                available_memory_bytes: if trimmed == ":pressure" {
                    0
                } else {
                    8 * 1024 * 1024 * 1024
                },
                memory_pressure: trimmed == ":pressure",
                foreground: if trimmed == ":gaming" {
                    ForegroundClass::Gaming
                } else {
                    ForegroundClass::Normal
                },
            };
            match core.request_resource_observation(sample, &cancel.token()) {
                Ok(pending) => print_pending(&pending),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            continue;
        }
        if trimmed == ":standby" {
            match core.request_standby(&cancel.token()) {
                Ok(pending) => print_pending(&pending),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            continue;
        }
        if trimmed == ":stop" {
            match core.emergency_stop(&cancel.token()) {
                Ok(unloaded) => println!("Stopped; unloaded={unloaded:?}"),
                Err(error) => eprintln!("error [{}]: {error}", error.category()),
            }
            cancel = CancelSource::new();
            continue;
        }
        match core.handle_text(trimmed, &cancel.token()) {
            Ok(turn) => print_turn(&turn),
            Err(error) => eprintln!("error [{}]: {error}", error.category()),
        }
    }
    Ok(())
}

fn print_pending(pending: &PendingAction) {
    println!(
        "Confirmation required: {}. Say or type 'yes' to approve or 'no' to deny. Typed commands: :confirm {} or :deny {}.",
        pending.summary(),
        pending.id(),
        pending.id()
    );
}

fn print_turn(turn: &TurnResult) {
    if let Some(notice) = turn.notice.as_deref() {
        println!("warning: {notice}");
    }
    println!("{}", turn.response);
    println!(
        "[{:?}/{:?}/{}/{}us/{}]",
        turn.route,
        turn.status,
        turn.language,
        turn.elapsed.as_micros(),
        turn.resource_state.as_str()
    );
}

fn parse_options() -> Result<Option<Options>> {
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => options.demo = true,
            "--enable-write" => options.enable_write = true,
            "--enable-launch" => options.enable_launch = true,
            "--allow-root" => {
                let root = next_value(&mut args, "--allow-root")?;
                let path = PathBuf::from(root);
                if !path.is_absolute() {
                    return Err(CoreError::InvalidInput(
                        "--allow-root requires an absolute path".to_string(),
                    ));
                }
                options.roots.push(path);
            }
            "--once" => options.once = Some(next_value(&mut args, "--once")?),
            "--vault-root" => {
                let root = PathBuf::from(next_value(&mut args, "--vault-root")?);
                if !root.is_absolute() {
                    return Err(CoreError::InvalidInput(
                        "--vault-root requires an absolute path".to_string(),
                    ));
                }
                options.vault_root = Some(root);
            }
            "--vault-settings" => {
                let path = PathBuf::from(next_value(&mut args, "--vault-settings")?);
                if !path.is_absolute() {
                    return Err(CoreError::InvalidInput(
                        "--vault-settings requires an absolute path".to_string(),
                    ));
                }
                options.vault_settings = Some(path);
            }
            "--echo-executable" => {
                let path = PathBuf::from(next_value(&mut args, "--echo-executable")?);
                if !path.is_absolute() {
                    return Err(CoreError::InvalidInput(
                        "--echo-executable requires an absolute path".to_string(),
                    ));
                }
                options.echo_executable = Some(path);
            }
            "--memory-file" => {
                options.memory_file = Some(PathBuf::from(next_value(&mut args, "--memory-file")?));
            }
            "--full-access-settings" => {
                options.full_access_settings = Some(PathBuf::from(next_value(
                    &mut args,
                    "--full-access-settings",
                )?));
            }
            "--action-log" => {
                options.action_log = Some(PathBuf::from(next_value(&mut args, "--action-log")?));
            }
            "--resident-budget-bytes" => {
                let value = next_value(&mut args, "--resident-budget-bytes")?;
                options.resident_budget_bytes = Some(value.parse().map_err(|_| {
                    CoreError::InvalidInput(
                        "--resident-budget-bytes needs an unsigned integer".to_string(),
                    )
                })?);
            }
            "--llama-server" => {
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.server_binary = Some(PathBuf::from(next_value(&mut args, "--llama-server")?));
            }
            "--llama-model" => {
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.model_path = Some(PathBuf::from(next_value(&mut args, "--llama-model")?));
            }
            "--api-key-file" => {
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.api_key_file = Some(PathBuf::from(next_value(&mut args, "--api-key-file")?));
            }
            "--port" => {
                let value = next_value(&mut args, "--port")?;
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.port = value
                    .parse()
                    .map_err(|_| CoreError::InvalidInput("--port needs an integer".to_string()))?;
            }
            "--threads" => {
                let value = next_value(&mut args, "--threads")?;
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.threads = Some(value.parse().map_err(|_| {
                    CoreError::InvalidInput("--threads needs an integer".to_string())
                })?);
            }
            "--context-tokens" => {
                let value = next_value(&mut args, "--context-tokens")?;
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.context_tokens = value.parse().map_err(|_| {
                    CoreError::InvalidInput("--context-tokens needs an integer".to_string())
                })?;
            }
            "--no-prompt-cache" => {
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.prompt_cache = false;
            }
            "--cache-ram-mib" => {
                let value = next_value(&mut args, "--cache-ram-mib")?;
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.cache_ram_mib = value.parse().map_err(|_| {
                    CoreError::InvalidInput("--cache-ram-mib needs an integer".to_string())
                })?;
            }
            "--legacy-intent-schema" => {
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.intent_schema_mode = IntentSchemaMode::Legacy;
            }
            "--gbnf-intent-schema" => {
                let llama = options.llama.get_or_insert_with(LlamaOptions::default);
                llama.configured = true;
                llama.intent_schema_mode = IntentSchemaMode::Gbnf;
            }
            "--specialist-llama-server" => {
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.server_binary = Some(PathBuf::from(next_value(
                    &mut args,
                    "--specialist-llama-server",
                )?));
            }
            "--specialist-llama-model" => {
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.model_path = Some(PathBuf::from(next_value(
                    &mut args,
                    "--specialist-llama-model",
                )?));
            }
            "--specialist-api-key-file" => {
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.api_key_file = Some(PathBuf::from(next_value(
                    &mut args,
                    "--specialist-api-key-file",
                )?));
            }
            "--specialist-port" => {
                let value = next_value(&mut args, "--specialist-port")?;
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.port = value.parse().map_err(|_| {
                    CoreError::InvalidInput("--specialist-port needs an integer".to_string())
                })?;
            }
            "--specialist-threads" => {
                let value = next_value(&mut args, "--specialist-threads")?;
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.threads = Some(value.parse().map_err(|_| {
                    CoreError::InvalidInput("--specialist-threads needs an integer".to_string())
                })?);
            }
            "--specialist-context-tokens" => {
                let value = next_value(&mut args, "--specialist-context-tokens")?;
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.context_tokens = value.parse().map_err(|_| {
                    CoreError::InvalidInput(
                        "--specialist-context-tokens needs an integer".to_string(),
                    )
                })?;
            }
            "--specialist-no-prompt-cache" => {
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.prompt_cache = false;
            }
            "--specialist-cache-ram-mib" => {
                let value = next_value(&mut args, "--specialist-cache-ram-mib")?;
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.cache_ram_mib = value.parse().map_err(|_| {
                    CoreError::InvalidInput(
                        "--specialist-cache-ram-mib needs an integer".to_string(),
                    )
                })?;
            }
            "--specialist-legacy-intent-schema" => {
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.intent_schema_mode = IntentSchemaMode::Legacy;
            }
            "--specialist-gbnf-intent-schema" => {
                let llama = options
                    .specialist_llama
                    .get_or_insert_with(LlamaOptions::specialist);
                llama.configured = true;
                llama.intent_schema_mode = IntentSchemaMode::Gbnf;
            }
            "--help" | "-h" => return Ok(None),
            _ => return Err(CoreError::InvalidInput(format!("Unknown argument '{arg}'"))),
        }
    }
    if options.vault_settings.is_some() && options.vault_root.is_none() {
        return Err(CoreError::InvalidInput(
            "--vault-settings requires --vault-root".to_string(),
        ));
    }
    if let Some(llama) = options.llama.as_ref() {
        llama.validate(false)?;
    }
    if let Some(specialist) = options.specialist_llama.as_ref() {
        specialist.validate(true)?;
        if options.llama.is_none() {
            return Err(CoreError::InvalidInput(
                "Specialist inference requires a configured primary model via --llama-server, --llama-model, and --api-key-file".to_string(),
            ));
        }
        if specialist.port == options.llama.as_ref().expect("primary checked").port {
            return Err(CoreError::InvalidInput(
                "Primary and specialist llama-server ports must be different".to_string(),
            ));
        }
    }
    Ok(Some(options))
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String> {
    args.next()
        .ok_or_else(|| CoreError::InvalidInput(format!("{flag} needs a value")))
}

fn print_usage() {
    println!("jarvis [--demo] [--allow-root ABSOLUTE_PATH]... [--enable-write] [--enable-launch] [--once TEXT]");
    println!("       [--vault-root ABSOLUTE_PATH [--vault-settings PATH]] [--echo-executable ABSOLUTE_PATH] [--memory-file PATH] [--full-access-settings PATH --action-log PATH] [--resident-budget-bytes N]");
    println!("       [--llama-server PATH --llama-model PATH --api-key-file PATH [--port N] [--threads N] [--context-tokens N] [--cache-ram-mib N] [--no-prompt-cache] [--legacy-intent-schema | --gbnf-intent-schema]]");
    println!("       [--specialist-llama-server PATH --specialist-llama-model PATH --specialist-api-key-file PATH [--specialist-port N] [--specialist-threads N] [--specialist-context-tokens N] [--specialist-cache-ram-mib N] [--specialist-no-prompt-cache] [--specialist-legacy-intent-schema | --specialist-gbnf-intent-schema]]");
    println!("Specialist flags require primary real inference and default to port 9932. Demo adapters are synthetic. Without real inference flags, --demo also uses a scripted model. --vault-root enables guarded local Markdown search, explicit confirmed Inbox memory writes and #today reading; it creates no index or cache. Owner excludes are read from version-2 LyfeOS settings without migration. Safe mode is the default; Full Access requires the Settings disclaimer and exact typed acceptance and never skips memory-write confirmation.");
}
