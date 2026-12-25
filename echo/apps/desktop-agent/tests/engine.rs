//! Switching engines and models, with fake servers on loopback.

use desktop_agent::{
    BigModel, Engine, PlanContext, Planner, PlannerCancellation, PlannerConfig, PlannerKind,
};
use serde_json::{json, Value};
use settings::{
    register_providers, Consent, MemoryPersistence, PerUserConfigBackend, Registry, SettingValue,
    SettingsStore, ECHO_BIG_ENGINE, ECHO_BIG_MODEL, ECHO_CLOUD_SEES_SCREEN, ECHO_ENGINE,
    ECHO_ENGINE_URL, ECHO_MODEL, ECHO_WORDS,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::Duration;

struct Request {
    path: String,
    head: String,
    body: Value,
}

/// Answers every request with one streamed reply until the test ends.
fn engine(reply: &str) -> (String, Receiver<Request>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let event = json!({"choices": [{"delta": {"content": reply}}]});
    let answer = format!("data: {event}\n\ndata: [DONE]\n\n");
    let (sender, requests) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut head).unwrap() > 0);
            }
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .map_or(0, |length| length.parse().unwrap());
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
            let request = Request {
                path: head.split(' ').nth(1).unwrap().to_string(),
                body: serde_json::from_slice(&body).unwrap(),
                head,
            };
            if sender.send(request).is_err() {
                return;
            }
        }
    });
    (url, requests)
}

fn next(requests: &Receiver<Request>) -> Request {
    requests.recv_timeout(Duration::from_secs(3)).unwrap()
}

fn silent(requests: &Receiver<Request>) -> bool {
    matches!(
        requests.recv_timeout(Duration::from_millis(150)),
        Err(RecvTimeoutError::Timeout)
    )
}

fn local(engine: Engine, url: String) -> PlannerConfig {
    PlannerConfig {
        planner: PlannerKind::Local,
        engine,
        llama_url: url,
        llama_model: "small".into(),
        ..PlannerConfig::default()
    }
}

/// Every chunk the planner hands over to be run.
fn stream(planner: &mut dyn Planner, task: &str) -> Result<Vec<String>, String> {
    let mut chunks = Vec::new();
    planner.plan_stream_with_context(
        task,
        &PlanContext::default(),
        &PlannerCancellation::new(),
        &mut |chunk| {
            chunks.push(chunk.to_string());
            Ok(())
        },
    )?;
    Ok(chunks)
}

#[test]
fn a_bigger_model_in_magnitude_gets_its_own_path_and_the_short_instructions() {
    let (url, requests) = engine("press f5\n");
    let mut config = local(Engine::LlamaCpp, "http://127.0.0.1:1".into());
    config.big = Some(BigModel {
        engine: Engine::Magnitude,
        url,
        model: "local:gemma-q4:ac05".into(),
    });
    stream(
        config.build().unwrap().as_mut(),
        "open Notepad, then write my list",
    )
    .unwrap();
    let request = next(&requests);
    assert_eq!(request.path, "/inference/v1/chat/completions");
    assert_eq!(
        request.body["chat_template_kwargs"]["enable_thinking"],
        false
    );
    assert!(request.body.get("grammar").is_none());
    let instructions = request.body["messages"][0]["content"].as_str().unwrap();
    assert!(instructions.contains("one command at a time"));
}

#[test]
fn llama_cpp_gets_the_grammar_and_the_words_and_other_engines_do_not_get_the_grammar() {
    let (url, requests) = engine("press f5\n");
    let mut config = local(Engine::LlamaCpp, url.clone());
    config.words = vec!["Tern".into(), "Obsidian".into()];
    stream(config.build().unwrap().as_mut(), "refresh it").unwrap();
    let body = next(&requests).body;
    let grammar = body["grammar"].as_str().unwrap();
    assert!(grammar.contains("root ::="));
    assert!(!grammar.contains('\r'), "grammar must use LF line endings");
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    let asked = body["messages"].as_array().unwrap().last().unwrap();
    let asked = asked["content"].as_str().unwrap();
    assert!(asked.contains("Tern, Obsidian"), "{asked}");

    for other in [Engine::Strata, Engine::Radiance, Engine::Other] {
        let mut planner = local(other, url.clone()).build().unwrap();
        stream(planner.as_mut(), "refresh it").unwrap();
        let body = next(&requests).body;
        assert!(body.get("grammar").is_none(), "{other:?}");
        assert!(body.get("cache_prompt").is_none(), "{other:?}");
    }
}

#[test]
fn unsloth_gets_its_key_from_the_environment_only() {
    // No other test in this file reads this variable.
    std::env::set_var("UNSLOTH_STUDIO_AUTH_TOKEN", "sk-unsloth-test");
    let (url, requests) = engine("press f5\n");
    let mut planner = local(Engine::Unsloth, url).build().unwrap();
    stream(planner.as_mut(), "refresh it").unwrap();
    let request = next(&requests);
    assert!(request
        .head
        .contains("Authorization: Bearer sk-unsloth-test"));
    assert_eq!(request.body["enable_thinking"], false);
}

#[test]
fn a_command_the_model_only_thought_about_never_runs() {
    let thoughts = "<think>\npress alt+f4\n</think>\npress f5\n";
    let (url, _requests) = engine(thoughts);
    let mut planner = local(Engine::Other, url).build().unwrap();
    let chunks = stream(planner.as_mut(), "refresh it").unwrap();
    assert_eq!(chunks.concat().trim(), "press f5");

    let (url, _requests) = engine("<think>\npress alt+f4\n");
    let mut planner = local(Engine::Other, url).build().unwrap();
    assert!(stream(planner.as_mut(), "refresh it")
        .unwrap_err()
        .contains("turn thinking off"));
}

#[test]
fn long_requests_go_to_the_big_model_which_is_unloaded_afterwards() {
    let (small_url, small) = engine("press f5\n");
    let (big_url, big) = engine("press f6\n");
    let mut config = local(Engine::LlamaCpp, small_url);
    config.big = Some(BigModel {
        engine: Engine::LlamaCpp,
        url: big_url,
        model: "loyal-6gb".into(),
    });
    let mut planner = config.build().unwrap();

    assert_eq!(
        stream(planner.as_mut(), "refresh it").unwrap(),
        ["press f5\n"]
    );
    planner.finished();
    assert_eq!(next(&small).path, "/v1/chat/completions");
    assert!(silent(&small), "the quick model stays loaded");
    assert!(silent(&big));

    let long = "open my notes and then write a list";
    assert_eq!(stream(planner.as_mut(), long).unwrap(), ["press f6\n"]);
    planner.finished();
    assert_eq!(next(&big).body["model"], "loyal-6gb");
    let unload = next(&big);
    assert_eq!(unload.path, "/models/unload");
    assert_eq!(unload.body, json!({"model": "loyal-6gb"}));
    assert!(silent(&small));
}

#[test]
fn the_small_model_takes_over_when_the_big_one_is_not_running() {
    let (small_url, small) = engine("press f5\n");
    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let gone_url = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let mut config = local(Engine::LlamaCpp, small_url);
    config.big = Some(BigModel {
        url: gone_url,
        ..BigModel::default()
    });
    let mut planner = config.build().unwrap();
    let long = "open my notes and then write a list";
    assert_eq!(stream(planner.as_mut(), long).unwrap(), ["press f5\n"]);
    next(&small);
}

#[test]
fn settings_pick_the_engine_and_models_and_only_loopback_is_allowed() {
    let path = std::env::temp_dir().join(format!("echo-engine-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut registry = Registry::new();
    register_providers(&mut registry).unwrap();
    let mut store = SettingsStore::open(
        registry,
        PerUserConfigBackend::new(&path),
        MemoryPersistence::new(),
    )
    .unwrap();
    let load = || PlannerConfig::default().with_settings(Some(&path));
    assert_eq!(load().unwrap().planner, PlannerKind::Lines);

    let mut set = |key: &str, value: SettingValue| {
        store.set(key, value, Consent::Granted).unwrap();
    };
    set(ECHO_ENGINE, "strata".into());
    assert!(load().unwrap_err().contains("model"), "Strata needs a name");
    set(ECHO_MODEL, "qwen".into());
    set(ECHO_BIG_ENGINE, "llama.cpp".into());
    set(ECHO_BIG_MODEL, "loyal-6gb".into());
    set(ECHO_WORDS, SettingValue::StringList(vec!["Tern".into()]));
    let config = load().unwrap();
    assert_eq!(config.planner, PlannerKind::Local);
    assert_eq!(config.engine, Engine::Strata);
    assert_eq!(config.llama_model, "qwen");
    assert_eq!(config.big.as_ref().unwrap().model, "loyal-6gb");
    assert_eq!(config.words, ["Tern"]);

    set(ECHO_BIG_ENGINE, "off".into());
    assert!(load().unwrap().big.is_none());
    // A cloud model only when picked by name, and it sees nothing by default.
    set(ECHO_BIG_ENGINE, "claude code".into());
    set(ECHO_BIG_MODEL, "".into());
    let config = load().unwrap();
    assert!(!config.engine.is_cloud());
    assert_eq!(config.big.as_ref().unwrap().engine, Engine::ClaudeCode);
    assert!(!config.cloud_sees_screen);
    set(ECHO_CLOUD_SEES_SCREEN, true.into());
    assert!(load().unwrap().cloud_sees_screen);
    // Moving to another service keeps the model of that name, or its default.
    for (engine, saved, used) in [
        ("claude code", "claude-sonnet-5-6", "sonnet"),
        ("codex", "gpt-6-luna", "gpt-6-luna"),
        ("codex", "sonnet", ""),
        ("llama.cpp", "gpt-6.3-astra", ""),
        ("claude code", "claude-new-9", "claude-new-9"),
    ] {
        set(ECHO_BIG_ENGINE, engine.into());
        set(ECHO_BIG_MODEL, saved.into());
        assert_eq!(load().unwrap().big.unwrap().model, used, "{engine} {saved}");
    }
    set(ECHO_BIG_ENGINE, "claude api".into());
    assert!(load().unwrap_err().contains("ECHO_CLAUDE_KEY"));
    set(ECHO_BIG_ENGINE, "off".into());

    set(ECHO_ENGINE_URL, "http://example.com:8080".into());
    assert!(load().unwrap_err().contains("127.0.0.1"));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_server_that_thinks_before_it_answers_is_waited_for() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 64 * 1024];
        while !String::from_utf8_lossy(&request).contains("refresh it") {
            assert!(stream.read(&mut request).unwrap() > 0);
        }
        std::thread::sleep(Duration::from_millis(400));
        let event = json!({"choices": [{"delta": {"content": "press f5\n"}}]});
        let answer = format!("data: {event}\n\ndata: [DONE]\n\n");
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{answer}",
            answer.len()
        );
    });
    let mut planner = local(Engine::LlamaCpp, url).build().unwrap();
    assert_eq!(
        stream(planner.as_mut(), "refresh it").unwrap(),
        ["press f5\n"]
    );
}
