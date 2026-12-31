mod common;

use common::model_spec;
use jarvis_core::{
    model::mock::ScriptedProvider, CancelToken, JarvisCore, ModelRole, RouteSource, TurnStatus,
};

fn answer_response(text: &str) -> String {
    format!(r#"{{"type":"response","text":"{text}"}}"#)
}

fn core_with_responses(responses: Vec<String>) -> (JarvisCore, jarvis_core::model::mock::ScriptedProviderHandle) {
    let (provider, handle) = ScriptedProvider::new(responses);
    let mut builder = JarvisCore::builder();
    builder
        .register_model(
            model_spec("scripted", ModelRole::Core, 1024),
            Box::new(provider),
        )
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    (builder.build().unwrap(), handle)
}

#[test]
fn plain_questions_send_at_most_twelve_kilobytes_of_history() {
    // Each sentence carries new words. The repeat cleaner drops repeated
    // sentences, so filler must not repeat the same sentence four times.
    let responses: Vec<String> = (0..20)
        .map(|turn| {
            let answer = format!(
                "For turn {turn}, a plain answer with enough words to make the conversation history grow steadily. This is the second sentence for turn {turn}. This is the third sentence for turn {turn}. This is the fourth sentence for turn {turn}. A fifth sentence for turn {turn} makes the history large enough."
            );
            answer_response(&answer)
        })
        .collect();
    let mut responses = responses;
    responses.push(answer_response("A tool-shaped request can keep the larger history."));
    let (mut core, handle) = core_with_responses(responses);
    for turn in 0..20 {
        let result = core
            .handle_text("Tell me something interesting about space.", &CancelToken::new())
            .unwrap_or_else(|error| panic!("plain turn {turn} failed: {error}"));
        assert_eq!(result.status, TurnStatus::Completed);
        assert_eq!(result.route, RouteSource::Model);
    }
    let plain_history = handle.last_request().expect("last plain request").context;
    let plain_bytes: usize = plain_history.iter().map(|message| message.text.len()).sum();
    assert!(!plain_history.is_empty(), "plain history was empty");
    assert!(
        plain_bytes > 4 * 1024,
        "the test needs enough history to show the larger plain window: {plain_bytes} bytes"
    );
    assert!(
        plain_bytes <= 12 * 1024,
        "plain history sent {plain_bytes} bytes"
    );

    // A request that still goes to the model (not Core's deterministic Echo
    // route) keeps the larger history window.
    let result = core
        .handle_text("Write a long story about space.", &CancelToken::new())
        .expect("action turn");
    assert_eq!(result.status, TurnStatus::Completed);
    assert_eq!(result.route, RouteSource::Model);
    let other_history = handle.last_request().expect("last request").context;
    let other_bytes: usize = other_history.iter().map(|message| message.text.len()).sum();
    assert!(
        other_bytes > 4 * 1024,
        "the test needs enough history to show the larger window: {other_bytes} bytes"
    );
}
