//! desktop-agent serve [--port 8765] [--config PATH] [--settings PATH]
//! desktop-agent echo                                Linux: Echo itself, brain and hands, while it is on
//! desktop-agent look [SECONDS]                      Linux: the names Echo sees in the window in front then
//! desktop-agent check "press ctrl+t"                 show what the safety gate says
//! desktop-agent history | forget-history
//! desktop-agent mcp                                 for Claude Code, Codex and others
//! desktop-agent save-macro TASK_ID NAME | run-macro NAME

use desktop_agent::{
    check_lines, control, indicator, session, Brain, EchoSettings, LocalState, PlannerConfig,
};
use std::path::PathBuf;
use std::process::ExitCode;

fn option<'a>(args: &'a [String], flag: &str) -> Result<Option<&'a str>, String> {
    match args.iter().position(|arg| arg == flag) {
        Some(index) => args
            .get(index + 1)
            .map(|value| Some(value.as_str()))
            .ok_or_else(|| format!("{flag} needs a value")),
        None => Ok(None),
    }
}

fn history_value() -> Result<serde_json::Value, String> {
    match control::ControlClient::from_env()
        .and_then(|client| client.call(serde_json::json!({"op": "history"})))
    {
        Ok(value) => Ok(value),
        Err(error) if error.contains("not running") => LocalState::default()
            .history()
            .map(|entries| desktop_agent::speed::history_value(&entries)),
        Err(error) => Err(error),
    }
}

fn forget_history() -> Result<serde_json::Value, String> {
    match control::ControlClient::from_env()
        .and_then(|client| client.call(serde_json::json!({"op": "forget_history"})))
    {
        Ok(value) => Ok(value),
        Err(error) if error.contains("not running") => {
            LocalState::default().forget_history()?;
            Ok(serde_json::json!({"forgotten": true}))
        }
        Err(error) => Err(error),
    }
}

fn print_history(value: &serde_json::Value) -> Result<(), String> {
    let entries = value
        .as_array()
        .ok_or_else(|| "Echo history reply is not an array".to_string())?;
    for entry in entries {
        let id = entry
            .get("task_id")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "Echo history entry has no task id".to_string())?;
        let result = entry
            .get("result")
            .or_else(|| entry.get("outcome"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown");
        let mode = entry
            .get("mode")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let title = entry
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        println!("{id}\t{result}\t{mode}\t{title}");
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => {
            let port = match option(&args, "--port") {
                Ok(Some(value)) => match value.parse::<u16>() {
                    Ok(port) => port,
                    Err(_) => {
                        eprintln!("--port must be a valid TCP port");
                        return ExitCode::FAILURE;
                    }
                },
                Ok(None) => 8765,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            let config_path = match option(&args, "--config") {
                Ok(value) => value.map(PathBuf::from),
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            let settings_path = match option(&args, "--settings") {
                Ok(value) => value.map(PathBuf::from),
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            let config = match PlannerConfig::load(config_path.as_deref())
                .and_then(|config| config.with_settings(settings_path.as_deref()))
            {
                Ok(config) => config,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            let planner = match config.build() {
                Ok(planner) => planner,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(error) = EchoSettings::load(settings_path.as_deref()) {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
            let indicator_config = match indicator::load_config(settings_path.as_deref()) {
                Ok(config) => config,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            if port == 0 {
                eprintln!("--port must be greater than zero");
                return ExitCode::FAILURE;
            }
            let session_listener = match session::bind(port) {
                Ok(listener) => listener,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            let session_config = config.clone();
            let session_handle = session::SessionHandle::with_local_state(LocalState::default());
            let indicator_events = match session_handle.subscribe() {
                Ok(events) => events,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            let paused = session_handle.clone();
            let indicator =
                indicator::start(indicator_events, indicator_config, move |button| paused.press(button));
            let control_handle = session_handle.clone();
            std::thread::spawn(move || {
                if let Err(error) = session::serve_with_handle(
                    session_listener,
                    session_config,
                    settings_path,
                    session_handle,
                ) {
                    eprintln!("Echo session listener stopped: {error}");
                }
            });
            let Some(path) = control::endpoint_path(port) else {
                eprintln!("could not find your user folder");
                return ExitCode::FAILURE;
            };
            let token = control::new_token();
            let exit = match control::bind(&path, &token) {
                Ok((l, _endpoint)) => {
                    println!(
                        "Desktop Agent brain ready ({}); Echo session ws://127.0.0.1:{}/v1/session. Ctrl+C to stop.",
                        path.display(),
                        port
                    );
                    control::serve(l, token, Brain::with_session(planner, control_handle));
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
            drop(indicator);
            exit
        }
        #[cfg(target_os = "linux")]
        Some("echo") => desktop_agent::linux::keep(),
        #[cfg(target_os = "linux")]
        Some(what @ ("hands" | "look")) => match if what == "hands" {
            desktop_agent::linux::hands()
        } else {
            desktop_agent::linux::look(args.get(1).and_then(|wait| wait.parse().ok()).unwrap_or(0))
        } {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("check") => {
            for c in check_lines(&args[1..].join("\n")) {
                println!("{:9} {}  {}", c.verdict, c.line, c.reason);
            }
            ExitCode::SUCCESS
        }
        Some("mcp") => {
            let served = control::ControlClient::from_env().and_then(|client| {
                let server = desktop_agent::mcp::Server::new(client);
                server.run().map_err(|error| error.to_string())
            });
            match served {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("history") => match history_value().and_then(|value| print_history(&value)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("forget-history") => match forget_history() {
            Ok(_) => {
                println!("Echo history forgotten; saved macros were kept.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("save-macro") => {
            let id = args.get(1).and_then(|value| value.parse::<u64>().ok());
            let name = args
                .get(2..)
                .map(|values| values.join(" "))
                .unwrap_or_default();
            let result = id
                .ok_or_else(|| "save-macro needs a numeric task id and name".to_string())
                .and_then(|id| {
                    desktop_agent::speed::validate_macro_name(&name)?;
                    control::ControlClient::from_env()?.call(serde_json::json!({
                        "op": "save_macro",
                        "id": id,
                        "name": name,
                    }))
                });
            match result {
                Ok(value) => {
                    println!("{value}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("run-macro") => {
            let name = args
                .get(1..)
                .map(|values| values.join(" "))
                .unwrap_or_default();
            let result = desktop_agent::speed::validate_macro_name(&name).and_then(|_| {
                control::ControlClient::from_env()?.call(serde_json::json!({
                    "op": "run_task",
                    "text": format!("macro:{name}"),
                    "macro": name,
                    "mode": "guide",
                }))
            });
            match result {
                Ok(value) => {
                    println!("{value}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            println!(
                "desktop-agent serve [--port 8765] [--config PATH] [--settings PATH]\ndesktop-agent check \"press ctrl+t\"\ndesktop-agent history\ndesktop-agent forget-history\ndesktop-agent mcp\ndesktop-agent save-macro TASK_ID NAME\ndesktop-agent run-macro NAME"
            );
            ExitCode::SUCCESS
        }
    }
}
