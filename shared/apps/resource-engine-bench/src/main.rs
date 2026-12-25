use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use resource_engine::PolicyConfig;
use resource_engine::SensorSource;
use resource_engine_bench::replay::{
    replay_file, write_envelope, write_json, ErrorRecord, JsonlRecord, PressureSummary,
    RecordingSummary, ReplaySummary,
};
use resource_engine_bench::sensors::{SensorOptions, WindowsSensorSource};
use resource_engine_bench::{BenchError, CappedAllocation, Result, MAX_PRESSURE_ALLOCATION_BYTES};

static RUNNING: AtomicBool = AtomicBool::new(true);

#[derive(Debug)]
struct RecordOptions {
    output: PathBuf,
    duration: Option<Duration>,
    sensor: SensorOptions,
    hold_memory_bytes: usize,
    memory_cap_bytes: usize,
}

#[derive(Debug)]
struct ReplayOptions {
    input: PathBuf,
    output: Option<PathBuf>,
}

#[derive(Debug, Default)]
struct LoopStats {
    sample_count: usize,
    sensor_warning_count: usize,
    error_count: usize,
    started_unix_ms: i64,
    ended_unix_ms: i64,
    duration_monotonic_ms: u64,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        print_help();
        return Ok(());
    };
    let args: Vec<String> = args.collect();
    match command.as_str() {
        "record" => record(parse_record_options(&args)?),
        "replay" => replay(parse_replay_options(&args)?),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        _ => Err(BenchError::InvalidArguments(format!(
            "unknown command {command}; expected record, replay, or help"
        ))),
    }
}

fn record(options: RecordOptions) -> Result<()> {
    let allocation = (options.hold_memory_bytes > 0)
        .then(|| CappedAllocation::new(options.memory_cap_bytes, options.hold_memory_bytes))
        .transpose()?;
    let mut source =
        WindowsSensorSource::new(options.sensor.clone()).map_err(BenchError::Sensor)?;
    let _ctrl_handler = CtrlHandlerGuard::install()?;
    let loop_result = record_loop(&mut source, &options);
    drop(allocation);
    let stats = loop_result?;
    let mut replay_error = (stats.error_count != 0)
        .then(|| "recording contains a sensor error; replay was not attempted".to_string());
    let replay = if stats.error_count == 0 {
        match replay_file(&options.output, PolicyConfig::default()) {
            Ok(summary) => {
                print_replay(&summary);
                Some(summary)
            }
            Err(error) => {
                eprintln!("replay failed: {error}");
                replay_error = Some(error.to_string());
                None
            }
        }
    } else {
        None
    };
    if replay.is_none() && replay_error.is_none() {
        replay_error = Some("replay failed; see diagnostics".to_string());
    }
    let pressure = (options.hold_memory_bytes > 0).then_some(PressureSummary {
        requested_bytes: options.hold_memory_bytes,
        cap_bytes: options.memory_cap_bytes,
        released: true,
    });
    let summary = RecordingSummary {
        schema_version: resource_engine_bench::JSONL_SCHEMA_VERSION,
        jsonl_path: options.output.to_string_lossy().into_owned(),
        sample_count: stats.sample_count,
        sensor_warning_count: stats.sensor_warning_count,
        started_unix_ms: stats.started_unix_ms,
        ended_unix_ms: stats.ended_unix_ms,
        duration_monotonic_ms: stats.duration_monotonic_ms,
        adapter: source.adapter(),
        allowlist_entries: source.allowlist_entries(),
        idle_timeout_seconds: options.sensor.idle_timeout_seconds,
        pressure,
        replay,
        replay_error,
    };
    let summary_path = summary_path(&options.output);
    write_json(&summary_path, &summary)?;
    println!(
        "recorded {} samples; summary: {}",
        stats.sample_count,
        summary_path.display()
    );
    Ok(())
}

fn record_loop(source: &mut WindowsSensorSource, options: &RecordOptions) -> Result<LoopStats> {
    if let Some(parent) = options.output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(&options.output)?;
    let mut writer = BufWriter::new(file);
    let started = Instant::now();
    let mut next_tick = started + Duration::from_secs(1);
    let mut stats = LoopStats {
        started_unix_ms: unix_time_ms()?,
        ..LoopStats::default()
    };
    RUNNING.store(true, Ordering::SeqCst);
    while RUNNING.load(Ordering::SeqCst) {
        if options
            .duration
            .is_some_and(|duration| started.elapsed() >= duration)
        {
            break;
        }
        sleep_until(next_tick);
        match source.next_sample() {
            Ok(Some(_)) => {
                let record = source.last_record().cloned().ok_or_else(|| {
                    BenchError::Sensor(
                        "sensor returned a sample without its JSON record".to_string(),
                    )
                })?;
                stats.sensor_warning_count += record.sensor_warnings.len();
                write_envelope(&mut writer, &JsonlRecord::Sample(Box::new(record)))?;
                writer.flush()?;
                stats.sample_count += 1;
            }
            Ok(None) => break,
            Err(error) => {
                let error_record = ErrorRecord {
                    schema_version: resource_engine_bench::JSONL_SCHEMA_VERSION,
                    sequence: stats.sample_count as u64 + 1,
                    monotonic_ms: started.elapsed().as_millis() as u64,
                    error: source
                        .last_error()
                        .map(str::to_string)
                        .unwrap_or_else(|| error.to_string()),
                };
                write_envelope(&mut writer, &JsonlRecord::Error(error_record))?;
                writer.flush()?;
                stats.error_count += 1;
                break;
            }
        }
        stats.duration_monotonic_ms = started.elapsed().as_millis() as u64;
        next_tick += Duration::from_secs(1);
        let now = Instant::now();
        if next_tick <= now {
            next_tick = now + Duration::from_secs(1);
        }
    }
    stats.ended_unix_ms = unix_time_ms()?;
    stats.duration_monotonic_ms = started.elapsed().as_millis() as u64;
    Ok(stats)
}

fn replay(options: ReplayOptions) -> Result<()> {
    let summary = replay_file(&options.input, PolicyConfig::default())?;
    print_replay(&summary);
    if let Some(output) = options.output {
        write_json(&output, &summary)?;
        println!("replay summary: {}", output.display());
    }
    Ok(())
}

fn print_replay(summary: &ReplaySummary) {
    for transition in &summary.transitions {
        let directive = &transition.directive;
        println!(
            "{} ms: {} -> {} ({}); action={}, tier={}, scan={}%, allow_specialist={}, cancel={}",
            transition.monotonic_ms,
            transition.from.as_deref().unwrap_or("None"),
            transition.to,
            transition.reason,
            directive.residency_action,
            directive.residency_tier,
            directive.max_background_scan_percent,
            directive.allow_specialist_load,
            directive.cancel_in_flight
        );
    }
    println!(
        "replayed {} samples; {} transitions; final state: {}",
        summary.sample_count,
        summary.transition_count,
        summary.final_state.as_deref().unwrap_or("None")
    );
}

fn parse_record_options(args: &[String]) -> Result<RecordOptions> {
    let mut output = None;
    let mut duration = None;
    let mut sensor = SensorOptions::default();
    let mut hold_memory_bytes = 0usize;
    let mut memory_cap_bytes = 512 * 1024 * 1024usize;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = option_value(args, &mut index, flag)?;
        match flag {
            "--output" => output = Some(PathBuf::from(value)),
            "--duration-seconds" => {
                let seconds = parse_number::<u64>(flag, value)?;
                if seconds == 0 {
                    return Err(BenchError::InvalidArguments(
                        "--duration-seconds must be greater than zero".to_string(),
                    ));
                }
                duration = Some(Duration::from_secs(seconds));
            }
            "--game-allowlist" => {
                sensor.game_allowlist = read_allowlist(Path::new(value))?;
            }
            "--idle-timeout-seconds" => {
                sensor.idle_timeout_seconds = parse_number(flag, value)?;
            }
            "--adapter-index" => sensor.adapter_index = Some(parse_number(flag, value)?),
            "--node-index" => sensor.node_index = parse_number(flag, value)?,
            "--hold-memory-mib" => {
                hold_memory_bytes = mib_to_bytes(flag, value)?;
            }
            "--memory-cap-mib" => {
                memory_cap_bytes = mib_to_bytes(flag, value)?;
            }
            _ => {
                return Err(BenchError::InvalidArguments(format!(
                    "unknown record option {flag}"
                )));
            }
        }
        index += 1;
    }
    if hold_memory_bytes > memory_cap_bytes {
        return Err(BenchError::InvalidArguments(
            "--hold-memory-mib cannot exceed --memory-cap-mib".to_string(),
        ));
    }
    if memory_cap_bytes > MAX_PRESSURE_ALLOCATION_BYTES {
        return Err(BenchError::InvalidArguments(format!(
            "--memory-cap-mib exceeds the hard maximum of {} MiB",
            MAX_PRESSURE_ALLOCATION_BYTES / (1024 * 1024)
        )));
    }
    Ok(RecordOptions {
        output: output.ok_or_else(|| {
            BenchError::InvalidArguments("record requires --output <path>".to_string())
        })?,
        duration,
        sensor,
        hold_memory_bytes,
        memory_cap_bytes,
    })
}

fn parse_replay_options(args: &[String]) -> Result<ReplayOptions> {
    let mut input = None;
    let mut output = None;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = option_value(args, &mut index, flag)?;
        match flag {
            "--input" => input = Some(PathBuf::from(value)),
            "--output" => output = Some(PathBuf::from(value)),
            _ => {
                return Err(BenchError::InvalidArguments(format!(
                    "unknown replay option {flag}"
                )));
            }
        }
        index += 1;
    }
    Ok(ReplayOptions {
        input: input.ok_or_else(|| {
            BenchError::InvalidArguments("replay requires --input <path>".to_string())
        })?,
        output,
    })
}

fn option_value<'a>(args: &'a [String], index: &mut usize, flag: &str) -> Result<&'a str> {
    *index += 1;
    args.get(*index)
        .map(String::as_str)
        .ok_or_else(|| BenchError::InvalidArguments(format!("{flag} requires a value")))
}

fn parse_number<T: std::str::FromStr>(flag: &str, value: &str) -> Result<T> {
    value
        .parse::<T>()
        .map_err(|_| BenchError::InvalidArguments(format!("{flag} received invalid value {value}")))
}

fn mib_to_bytes(flag: &str, value: &str) -> Result<usize> {
    let mib = parse_number::<usize>(flag, value)?;
    mib.checked_mul(1024 * 1024)
        .ok_or_else(|| BenchError::InvalidArguments(format!("{flag} is too large")))
}

fn read_allowlist(path: &Path) -> Result<Vec<String>> {
    let content = std::fs::read_to_string(path)?;
    Ok(content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect())
}

fn summary_path(output: &Path) -> PathBuf {
    let stem = output
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("recording");
    output.with_file_name(format!("{stem}.summary.json"))
}

fn sleep_until(deadline: Instant) {
    let now = Instant::now();
    if deadline > now {
        std::thread::sleep(deadline - now);
    }
}

fn unix_time_ms() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| BenchError::Sensor(format!("system clock is before Unix epoch: {error}")))?
        .as_millis() as i64)
}

fn print_help() {
    println!(
        "resource-engine-bench\n\n\
         record --output <jsonl> [--duration-seconds <n>] [--game-allowlist <file>] \\\n\
         [--idle-timeout-seconds <n>] [--adapter-index <n>] [--node-index <n>] \\\n\
         [--hold-memory-mib <n>] [--memory-cap-mib <n>]\n\n\
         replay --input <jsonl> [--output <summary.json>]\n\n\
         Recording defaults to 1 Hz until Ctrl+C. Idle timeout defaults to 900 seconds; 0 disables it. \\\n\
         Memory hold defaults to disabled, with a 512 MiB cap and a 2048 MiB hard maximum. \\\n\
         Replay only computes directives; it never executes them."
    );
}

#[cfg(windows)]
struct CtrlHandlerGuard;

#[cfg(windows)]
impl CtrlHandlerGuard {
    fn install() -> Result<Self> {
        unsafe { windows::Win32::System::Console::SetConsoleCtrlHandler(Some(ctrl_handler), true) }
            .map_err(|error| {
                BenchError::Sensor(format!("SetConsoleCtrlHandler failed: {error}"))
            })?;
        Ok(Self)
    }
}

#[cfg(windows)]
impl Drop for CtrlHandlerGuard {
    fn drop(&mut self) {
        unsafe {
            let _ =
                windows::Win32::System::Console::SetConsoleCtrlHandler(Some(ctrl_handler), false);
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn ctrl_handler(event: u32) -> windows::core::BOOL {
    use windows::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT};
    if matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT) {
        RUNNING.store(false, Ordering::SeqCst);
        windows::core::BOOL(1)
    } else {
        windows::core::BOOL(0)
    }
}

#[cfg(not(windows))]
struct CtrlHandlerGuard;

#[cfg(not(windows))]
impl CtrlHandlerGuard {
    fn install() -> Result<Self> {
        Ok(Self)
    }
}
