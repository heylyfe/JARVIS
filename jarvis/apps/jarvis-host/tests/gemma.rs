//! "Summon Gemma" against a pretend engine, in llama.cpp's and OpenAI's format.

use jarvis_core::model::mock::ScriptedProvider;
use jarvis_core::model::{ModelRole, ModelSpec};
use jarvis_host::HostCoreAdapter;
use lyfe_voice::contract::{Language, Transcription, VoiceInputEvent, VOICE_CONTRACT_VERSION};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::CancellationToken;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MINUTE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Engine {
    port: u16,
    model: &'static str,
    /// Every request, as its path and body.
    asked: Mutex<Vec<(String, String)>>,
    broken: Mutex<bool>,
    slow: Mutex<bool>,
}

impl Engine {
    fn start(model: &'static str) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let engine = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            model,
            ..Self::default()
        });
        let shared = Arc::clone(&engine);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let engine = Arc::clone(&shared);
                thread::spawn(move || engine.answer(stream.unwrap()));
            }
        });
        engine
    }

    fn answer(&self, mut stream: std::net::TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let path = line.split(' ').nth(1).unwrap_or_default().to_string();
        let mut length = 0;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if line.trim().is_empty() {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();
        self.asked.lock().unwrap().push((path.clone(), body));
        while *self.slow.lock().unwrap() && path.ends_with("completions") {
            thread::sleep(Duration::from_millis(5));
        }
        let (status, kind, text) = match path.as_str() {
            _ if *self.broken.lock().unwrap() => ("500 No", "text/plain", String::new()),
            "/v1/models" => (
                "200 OK",
                "application/json",
                format!(r#"{{"data":[{{"id":"{}"}}]}}"#, self.model),
            ),
            "/v1/chat/completions" => {
                let part = |words: &str| {
                    format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{words}\"}}}}]}}\n\n")
                };
                let words =
                    part("Rome was not") + &part(" built in a day. ") + &part("Gemma knows.");
                ("200 OK", "text/event-stream", words + "data: [DONE]\n\n")
            }
            _ => ("200 OK", "application/json", "{}".into()),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
    }

    fn count(&self, path: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|(asked, _)| asked == path).count()
    }

    fn last_question(&self) -> String {
        let asked = self.asked.lock().unwrap();
        let mut questions = asked
            .iter()
            .filter(|(path, _)| path.ends_with("completions"));
        questions.next_back().unwrap().1.clone()
    }
}

/// JARVIS with a pretend LFM 3, and this bigger model picked in the Jarvis
/// settings file. The bigger brain name comes from the catalog (derived
/// `echo.big_model`); `model` here only picks Gemma or another brain.
fn jarvis(port: u16, model: &str) -> (HostCoreAdapter, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Jarvis/settings.json");
    let bigger_brain = if model.to_lowercase().contains("gemma") {
        "gemma4-12b"
    } else {
        "qwen3-1.7b"
    };
    let value = serde_json::json!({
        "version": 1,
        "main_brain": "lfm3-1.7b",
        "bigger_brain": bigger_brain,
        "legacy_lyfeos": {
            "echo.big_engine": "llama.cpp",
            "echo.big_url": format!("http://127.0.0.1:{port}"),
            "echo.big_model": model
        }
    });
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();

    let mut adapter = HostCoreAdapter::new().unwrap();
    let (provider, _) =
        ScriptedProvider::repeating(r#"{"type":"response","text":"I am LFM."}"#.into());
    let spec = ModelSpec {
        id: "primary".into(),
        role: ModelRole::Core,
        estimated_resident_bytes: 1,
        estimated_dedicated_vram_bytes: 0,
        estimated_shared_vram_bytes: 0,
        context_tokens: 4096,
    };
    adapter
        .attach_model(spec, Box::new(provider), Language::English)
        .unwrap();
    adapter.use_settings(Some(path));
    adapter.rest_model(false);
    (adapter, dir)
}

/// What was said early, and what came at the end.
fn ask(adapter: &HostCoreAdapter, text: &str) -> (Vec<String>, String) {
    let mut transcription = Transcription::new(1, text.into(), Language::English, "test".into());
    transcription.is_final = true;
    let event = VoiceInputEvent::TranscriptionFinal {
        contract_version: VOICE_CONTRACT_VERSION.into(),
        transcription,
    };
    let mut early = Vec::new();
    let directive = adapter.handle_event_early(&event, &CancellationToken::new(), &mut |request| {
        early.push(request.text);
        Ok(true)
    });
    let rest = match directive.unwrap() {
        CoreDirective::Speak(request) => request.text,
        _ => String::new(),
    };
    (early, rest)
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "waited too long for: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn gemma_takes_over_the_conversation_and_gives_it_back() {
    let engine = Engine::start("Gemma-4-12B");
    let (jarvis, _dir) = jarvis(engine.port, "Gemma-4-12B");
    assert_eq!(ask(&jarvis, "Tell me about Rome").1, "I am LFM.");
    assert_eq!(jarvis.guest(Instant::now()), None);

    let (early, said) = ask(&jarvis, "Summon Gemma.");
    assert_eq!(early, ["Calling Gemma."]);
    assert_eq!(said, "Gemma is here. Go ahead.");
    assert_eq!(jarvis.guest(Instant::now()), Some("Gemma"));

    let (early, said) = ask(&jarvis, "And who built it?");
    assert_eq!(early, ["Rome was not built in a day."]);
    assert_eq!(said, "Gemma knows.");
    let question = engine.last_question();
    for part in ["Tell me about Rome", "I am LFM.", "And who built it?"] {
        assert!(question.contains(part), "{part} is not in {question}");
    }
    assert!(!question.contains("grammar"), "that is for Echo's commands");

    // What JARVIS knows by itself stays with him.
    assert!(ask(&jarvis, "what is 2 plus 2").1.contains('4'));

    assert!(ask(&jarvis, "Back to LFM.").1.starts_with("Gemma has left"));
    assert_eq!(jarvis.guest(Instant::now()), None);
    until("the memory to be given back", || {
        engine.count("/models/unload") == 1
    });
    assert_eq!(ask(&jarvis, "And now?").1, "I am LFM.");
}

#[test]
fn gemma_leaves_after_quiet_minutes_and_for_a_game() {
    let engine = Engine::start("gemma");
    let (jarvis, _dir) = jarvis(engine.port, "gemma");
    ask(&jarvis, "summon gemma");
    assert!(jarvis.guest(Instant::now() + 4 * MINUTE).is_some());
    assert!(jarvis.guest(Instant::now() + 6 * MINUTE).is_none());
    until("the memory", || engine.count("/models/unload") == 1);

    ask(&jarvis, "summon gemma");
    jarvis.rest_model(true);
    assert_eq!(jarvis.guest(Instant::now()), None);
    until("the memory", || engine.count("/models/unload") == 2);
    let (early, said) = ask(&jarvis, "summon gemma");
    assert!(early.is_empty());
    assert!(said.starts_with("Gemma can't come now"), "{said}");
}

#[test]
fn a_game_that_starts_while_gemma_loads_wins() {
    let engine = Engine::start("gemma");
    *engine.slow.lock().unwrap() = true;
    let (jarvis, _dir) = jarvis(engine.port, "gemma");
    thread::scope(|scope| {
        let summon = scope.spawn(|| ask(&jarvis, "summon gemma").1);
        until("the loading", || engine.count("/v1/chat/completions") == 1);
        assert!(jarvis.answering(), "the pill shows that something happens");
        jarvis.rest_model(true);
        assert!(summon.join().unwrap().starts_with("Gemma can't come now"));
    });
    *engine.slow.lock().unwrap() = false;
    assert_eq!(jarvis.guest(Instant::now()), None);
}

#[test]
fn every_reason_not_to_come_is_said_and_lfm_stays() {
    let engine = Engine::start("Qwen");
    let (other, _dir) = jarvis(engine.port, "Qwen");
    assert!(ask(&other, "summon gemma")
        .1
        .starts_with("Gemma isn't set up"));
    let (missing, _dir) = jarvis(engine.port, "gemma");
    assert!(ask(&missing, "summon gemma").1.contains("isn't downloaded"));
    *engine.broken.lock().unwrap() = true;
    let (broken, _dir) = jarvis(engine.port, "gemma");
    assert!(ask(&broken, "summon gemma").1.contains("could not load"));
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
    let (closed, _dir) = jarvis(free.unwrap().port(), "gemma");
    assert!(ask(&closed, "summon gemma").1.contains("is closed"));
    for jarvis in [other, missing, broken, closed] {
        assert_eq!(jarvis.guest(Instant::now()), None);
        assert_eq!(ask(&jarvis, "Tell me about Rome").1, "I am LFM.");
    }
}

#[test]
fn when_gemma_breaks_the_person_hears_it_and_lfm_goes_on() {
    let engine = Engine::start("gemma");
    let (jarvis, _dir) = jarvis(engine.port, "gemma");
    ask(&jarvis, "summon gemma");
    *engine.broken.lock().unwrap() = true;
    let (_, said) = ask(&jarvis, "Tell me about Rome");
    assert!(said.starts_with("Gemma stopped answering"), "{said}");
    assert_eq!(jarvis.guest(Instant::now()), None);
    assert_eq!(ask(&jarvis, "Tell me about Rome").1, "I am LFM.");
}

/// GEMMA_PORT is a real llama-server with any Gemma loaded.
#[test]
#[ignore = "needs a real engine with Gemma"]
fn a_real_gemma_goes_on_with_the_conversation() {
    let port = std::env::var("GEMMA_PORT").unwrap().parse().unwrap();
    let (jarvis, _dir) = jarvis(port, "gemma");
    ask(
        &jarvis,
        "My cat is called Miso. Tell me something nice about cats.",
    );
    let started = Instant::now();
    eprintln!("{:?} {:?}", ask(&jarvis, "summon gemma"), started.elapsed());
    assert!(jarvis.guest(Instant::now()).is_some());
    for said in [
        "What is my cat called?",
        "Could you tidy up my desktop for me?",
        "Why is the sky blue?",
    ] {
        let started = Instant::now();
        let (early, rest) = ask(&jarvis, said);
        eprintln!(
            "{said}\n  early: {early:?}\n  rest: {rest:?}\n  {:?}",
            started.elapsed()
        );
        assert!(!format!("{early:?}{rest}").contains('<'));
    }
}
