use jarvis_core::llama_server::{
    LlamaServerConfig, LlamaServerProvider, ENGINE_STARTING_MESSAGE,
};
use jarvis_core::model::mock::ScriptedProvider;
use jarvis_core::model::{ModelProvider, ModelRequest, ModelRole, ModelSpec};
use jarvis_core::ResourceUsage;
use jarvis_core::{CancelToken, CoreError, Result};
use jarvis_host::{DesktopAgentPort, DesktopTask, HostCoreAdapter};
use lyfe_voice::contract::{Language, Transcription, VoiceInputEvent, VOICE_CONTRACT_VERSION};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::CancellationToken;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn spec() -> ModelSpec {
    ModelSpec {
        id: "primary".into(),
        role: ModelRole::Core,
        estimated_resident_bytes: 1,
        estimated_dedicated_vram_bytes: 0,
        estimated_shared_vram_bytes: 0,
        context_tokens: 4096,
    }
}

fn adapter(provider: impl ModelProvider + 'static) -> HostCoreAdapter {
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter
        .attach_model(spec(), Box::new(provider), Language::English)
        .unwrap();
    adapter
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "waited too long for: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// What was said before the answer was finished, and what came with it.
fn ask(adapter: &HostCoreAdapter, text: &str) -> (Vec<String>, String) {
    let mut transcription = Transcription::new(1, text.into(), Language::English, "test".into());
    transcription.is_final = true;
    transcription.detected_language = Some(Language::English);
    let event = VoiceInputEvent::TranscriptionFinal {
        contract_version: VOICE_CONTRACT_VERSION.into(),
        transcription,
    };
    let mut early = Vec::new();
    let directive = adapter
        .handle_event_early(&event, &CancellationToken::new(), &mut |request| {
            early.push(request.text);
            Ok(true)
        })
        .unwrap();
    let rest = match directive {
        CoreDirective::Speak(request) => request.text,
        CoreDirective::None => String::new(),
        other => panic!("unexpected {other:?}"),
    };
    (early, rest)
}

fn reply(text: &str) -> String {
    format!(r#"{{"type":"response","text":"{text}"}}"#)
}

#[test]
fn an_invalid_model_tool_path_gets_a_spoken_answer_not_silence() {
    let call = r#"{"type":"tool_call","tool":"file_metadata","arguments":{"path":"notepad"}}"#;
    let (provider, model) = ScriptedProvider::repeating(call.into());
    let adapter = adapter(provider);
    adapter.rest_model(false);
    until("the warm-up", || model.complete_count() == 1);

    let (_, said) = ask(&adapter, "please help with this");
    assert!(!said.trim().is_empty(), "the failed action was silent");
    assert!(said.to_lowercase().contains("could not"), "{said}");
    assert_eq!(
        adapter.take_pill_notice().as_deref(),
        Some("Action needs more detail")
    );

    let (_, next) = ask(&adapter, "yes");
    assert!(!next.trim().is_empty(), "the next yes was silent");
}

struct TaggedStream {
    loaded: bool,
}

impl ModelProvider for TaggedStream {
    fn load(&mut self, _spec: &ModelSpec, _cancel: &CancelToken) -> Result<()> {
        self.loaded = true;
        Ok(())
    }

    fn unload(&mut self, _cancel: &CancelToken) -> Result<()> {
        self.loaded = false;
        Ok(())
    }

    fn complete(&mut self, _request: &ModelRequest, _cancel: &CancelToken) -> Result<String> {
        Ok(reply("The sky is blue.<|im_end|> Air scatters light."))
    }

    fn complete_streaming(
        &mut self,
        _request: &ModelRequest,
        _cancel: &CancelToken,
        on_words: &mut dyn FnMut(&str),
    ) -> Result<String> {
        on_words("The sky is blue.<|im_");
        on_words("end|> Air scatters light.");
        Ok(reply("The sky is blue.<|im_end|> Air scatters light."))
    }

    fn usage(&self) -> ResourceUsage {
        ResourceUsage::default()
    }

    fn is_loaded(&self) -> bool {
        self.loaded
    }
}

#[test]
fn spoken_answers_have_no_model_tags_and_do_not_repeat() {
    let adapter = adapter(TaggedStream { loaded: false });
    adapter.rest_model(false);
    let (early, rest) = ask(&adapter, "What is the colour of the sky?");
    let all = format!("{} {rest}", early.join(" ")).trim().to_string();
    assert!(!all.contains('<'), "{all}");
    assert!(!all.contains("im_end"), "{all}");
    assert_eq!(all.matches("The sky is blue.").count(), 1, "{all:?}");
    assert!(all.contains("Air scatters light."), "{all}");
}


#[test]
fn the_model_stays_loaded_and_rests_while_the_pc_needs_its_memory() {
    let (provider, model) = ScriptedProvider::repeating(reply("Paris."));
    let adapter = adapter(provider);
    thread::sleep(Duration::from_millis(30));
    assert_eq!(model.load_count(), 0, "loaded before a game was ruled out");

    adapter.rest_model(false);
    until("the warm-up", || model.complete_count() == 1);
    assert_eq!(ask(&adapter, "What is the capital of France?").1, "Paris.");
    assert_eq!(model.load_count(), 1);

    adapter.rest_model(true);
    let (_, said) = ask(&adapter, "What is the capital of France?");
    assert!(said.starts_with("I'm resting"), "{said}");
    until("the model to leave memory", || !model.is_loaded());
    assert_eq!(model.load_count(), 1);

    adapter.rest_model(false);
    until("the model to come back", || model.is_loaded());
}

#[test]
fn a_warmup_race_is_answered_with_plain_words_not_server_json() {
    let (provider, model) = ScriptedProvider::from_results(vec![
        Ok("ready".to_string()),
        Err(CoreError::ModelUnavailable(ENGINE_STARTING_MESSAGE.to_string())),
        Ok(reply("Ready.")),
    ]);
    let adapter = adapter(provider);
    adapter.rest_model(false);
    until("the warm-up", || model.complete_count() == 1);

    let (early, said) = ask(&adapter, "What is the capital of France?");
    assert!(early.is_empty(), "{early:?}");
    assert_eq!(
        said,
        "One moment, the engine is starting. Please try again shortly."
    );
    assert!(!said.contains("503") && !said.contains("shutting down"), "{said}");
    assert_eq!(
        adapter.take_pill_notice().as_deref(),
        Some("Engine is starting, try again in a moment")
    );
    assert_eq!(ask(&adapter, "What is the capital of France?").1, "Ready.");
}

/// A question right after game mode turns off must not stop at "not loaded".
#[test]
fn a_question_right_after_game_mode_off_gets_the_model_again() {
    let (provider, model) = ScriptedProvider::repeating(reply("Paris."));
    let adapter = adapter(provider);
    adapter.rest_model(false);
    until("the warm-up", || model.complete_count() == 1);
    assert_eq!(ask(&adapter, "What is the capital of France?").1, "Paris.");

    adapter.rest_model(true);
    until("the model to leave memory", || !model.is_loaded());
    let (_, resting) = ask(&adapter, "What is the capital of France?");
    assert!(resting.starts_with("I'm resting"), "{resting}");

    // No sleep and no wait for the model keeper: the question itself must
    // load the model again and answer.
    adapter.rest_model(false);
    let (_, said) = ask(&adapter, "What is the capital of France?");
    assert_eq!(said, "Paris.");
    assert!(model.load_count() >= 2, "the model was not loaded again");
}

#[test]
fn two_questions_at_once_both_get_plain_words_when_the_engine_is_starting() {
    let (provider, model) = ScriptedProvider::from_results(vec![
        Ok("ready".to_string()),
        Err(CoreError::ModelUnavailable(ENGINE_STARTING_MESSAGE.to_string())),
        Err(CoreError::ModelUnavailable(ENGINE_STARTING_MESSAGE.to_string())),
    ]);
    let adapter = adapter(provider);
    adapter.rest_model(false);
    until("the warm-up", || model.complete_count() == 1);

    let started = Instant::now();
    let answers = thread::scope(|scope| {
        let first = scope.spawn(|| ask(&adapter, "What is the capital of France?"));
        let second = scope.spawn(|| ask(&adapter, "What is the capital of Germany?"));
        vec![first.join().unwrap(), second.join().unwrap()]
    });
    assert!(started.elapsed() < Duration::from_secs(1));
    let expected = "One moment, the engine is starting. Please try again shortly.";
    for (_, said) in answers {
        assert_eq!(said, expected);
        assert!(!said.contains('{') && !said.contains("503"), "{said}");
    }
}

/// Writes its answer in two halves and waits for a go in between.
struct Slow {
    loaded: bool,
    go: Arc<Mutex<bool>>,
}

impl ModelProvider for Slow {
    fn load(&mut self, _spec: &ModelSpec, _cancel: &CancelToken) -> Result<()> {
        self.loaded = true;
        Ok(())
    }
    fn unload(&mut self, _cancel: &CancelToken) -> Result<()> {
        self.loaded = false;
        Ok(())
    }
    fn complete(&mut self, _request: &ModelRequest, _cancel: &CancelToken) -> Result<String> {
        Ok(reply("Ready."))
    }
    fn complete_streaming(
        &mut self,
        _request: &ModelRequest,
        cancel: &CancelToken,
        on_words: &mut dyn FnMut(&str),
    ) -> Result<String> {
        on_words("The sky is blue. ");
        on_words("Air scatters");
        while !*self.go.lock().unwrap() {
            cancel.check()?;
            thread::sleep(Duration::from_millis(2));
        }
        on_words(" blue light.");
        Ok(reply("The sky is blue. Air scatters blue light."))
    }
    fn usage(&self) -> ResourceUsage {
        ResourceUsage::default()
    }
    fn is_loaded(&self) -> bool {
        self.loaded
    }
}

#[test]
fn the_first_sentence_is_said_early_and_a_new_question_drops_the_rest() {
    let go = Arc::new(Mutex::new(false));
    let slow = Slow {
        loaded: false,
        go: Arc::clone(&go),
    };
    let adapter = adapter(slow);
    adapter.rest_model(false);
    thread::scope(|scope| {
        let turn = scope.spawn(|| ask(&adapter, "Why is the sky blue?"));
        until("the answer to begin", || adapter.answering());
        thread::sleep(Duration::from_millis(20));
        adapter.interrupt_answer();
        assert_eq!(
            turn.join().unwrap(),
            (vec!["The sky is blue.".to_string()], String::new())
        );
        assert!(!adapter.answering());

        let turn = scope.spawn(|| ask(&adapter, "Why is the sky blue?"));
        until("the answer to begin", || adapter.answering());
        adapter.rest_model(true);
        assert!(turn.join().unwrap().1.starts_with("I'm resting"));
    });
    *go.lock().unwrap() = true;
    adapter.rest_model(false);
    assert_eq!(
        ask(&adapter, "Why is the sky blue?"),
        (
            vec!["The sky is blue.".to_string()],
            "Air scatters blue light.".to_string()
        )
    );
}

struct NeverRun;

impl DesktopAgentPort for NeverRun {
    fn run_task(&self, task: &str, _cancel: &CancelToken) -> Result<DesktopTask> {
        panic!("started {task:?} without a yes")
    }
    fn task_status(&self, _id: u64, _cancel: &CancelToken) -> Result<DesktopTask> {
        Err(CoreError::ToolFailed("no task".into()))
    }
    fn stop(&self, _cancel: &CancelToken) -> Result<()> {
        Ok(())
    }
}

#[test]
fn a_task_the_model_came_up_with_never_starts_a_confirmation_even_hands_on() {
    let call =
        r#"{"type":"tool_call","tool":"desktop_agent","arguments":{"task":"delete my files"}}"#;
    let (provider, model) = ScriptedProvider::new(vec![
        reply("Ready."),
        call.into(),
        reply("I cannot start Desktop Agent from that."),
    ]);
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter
        .attach_model(spec(), Box::new(provider), Language::English)
        .unwrap();
    adapter.attach_hands_on_agent(Arc::new(NeverRun)).unwrap();
    adapter.set_screen_free(true).unwrap();
    adapter.rest_model(false);
    until("the model warm-up", || model.complete_count() >= 1);
    let (_, said) = ask(&adapter, "Tidy up a little for me");
    assert_eq!(said, "I cannot start Desktop Agent from that.");
    assert!(!said.contains("delete my files"), "{said}");
    assert!(adapter.pending_confirmation_id().unwrap().is_none());
}

/// LLAMA_SERVER and LLAMA_MODEL name a real llama-server and any GGUF model.
#[test]
#[ignore = "needs a real llama-server and a GGUF model"]
fn a_real_llama_server_answers_with_the_hosts_own_tools() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("key");
    std::fs::write(&key, "0123456789abcdef0123456789abcdef").unwrap();
    let path = |name: &str| std::env::var_os(name).expect(name).into();
    let mut config = LlamaServerConfig::new(path("LLAMA_SERVER"), path("LLAMA_MODEL"), key, 19_931);
    config.keep_on_cancel = true;
    let mut spec = spec();
    spec.context_tokens = 8192;
    let mut adapter = HostCoreAdapter::new().unwrap();
    adapter
        .attach_model(
            spec,
            Box::new(LlamaServerProvider::new(config)),
            Language::English,
        )
        .unwrap();
    adapter.attach_hands_on_agent(Arc::new(NeverRun)).unwrap();
    adapter.rest_model(false);
    let started = Instant::now();
    let event = VoiceInputEvent::TranscriptionFinal {
        contract_version: VOICE_CONTRACT_VERSION.into(),
        transcription: {
            let mut said = Transcription::new(
                1,
                "Tell me about the sky".into(),
                Language::English,
                "test".into(),
            );
            said.is_final = true;
            said
        },
    };
    let answer = adapter.handle_event(&event, &CancellationToken::new());
    eprintln!("{:?} after {:?}", answer, started.elapsed());
    if let Err(error) = answer {
        // A toy model may stop in the middle of its JSON; the server and the
        // grammar it was given must still have worked.
        assert!(
            ["output", "length"]
                .iter()
                .any(|word| error.to_string().contains(word)),
            "{error}"
        );
    }
}
