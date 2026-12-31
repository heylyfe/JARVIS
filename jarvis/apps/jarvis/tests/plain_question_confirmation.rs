mod common;

use common::model_spec;
use jarvis_core::{
    model::mock::ScriptedProvider, CancelToken, JarvisCore, Language, ModelIntent, ModelRole,
    RouteSource, TurnStatus,
};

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

fn screen_task_response(task: &str) -> String {
    format!(r#"{{"type":"screen_task","task":"{task}"}}"#)
}

fn answer_response(text: &str) -> String {
    format!(r#"{{"type":"response","text":"{text}"}}"#)
}

fn relative_path_tool_response() -> String {
    r#"{"type":"tool_call","tool":"file_metadata","arguments":{"path":"notepad"}}"#.to_string()
}

fn spoken(text: &str) -> jarvis_core::voice::TranscriptionResult {
    jarvis_core::voice::TranscriptionResult {
        session_id: 1,
        segment_id: 1,
        text: text.to_string(),
        language: jarvis_core::Language::English,
        language_confidence: Some(0.9),
        is_final: true,
        start_ms: 0,
        end_ms: 100,
    }
}

fn assert_action_asks_for_confirmation(
    core: &mut JarvisCore,
    preparation: &str,
) {
    let turn = core
        .handle_text("jarvis, can you open notepad?", &CancelToken::new())
        .unwrap_or_else(|error| panic!("{preparation}: action failed: {error}"));
    assert_eq!(turn.status, TurnStatus::ConfirmationRequired, "{preparation}");
    assert_eq!(turn.route, RouteSource::Confirmation, "{preparation}");
    let pending = turn.pending.as_ref().expect("confirmation pending");
    let call = pending.call().expect("tool call pending");
    assert_eq!(call.tool, "screen_task", "{preparation}");
    assert!(pending.summary().contains("open notepad"), "{preparation}: {}", pending.summary());
    assert!(
        !turn.response.to_lowercase().contains("absolute path"),
        "{preparation}: {}",
        turn.response
    );
}

#[test]
fn addressed_action_after_a_plain_or_refused_turn_asks_for_confirmation() {
    for preparation in ["plain typed", "plain spoken", "refusal"] {
        let responses = match preparation {
            "refusal" => vec![relative_path_tool_response(), relative_path_tool_response()],
            _ => vec![answer_response("Paris."), relative_path_tool_response()],
        };
        let (mut core, _) = core_with_responses(responses);
        match preparation {
            "plain spoken" => {
                let plain = core
                    .handle_transcription(&spoken("What is the capital of France?"), &CancelToken::new())
                    .unwrap_or_else(|error| panic!("{preparation}: plain turn failed: {error}"));
                assert_eq!(plain.status, TurnStatus::Completed, "{preparation}");
            }
            "refusal" => {
                let refused = core
                    .handle_text("run rm -rf /", &CancelToken::new())
                    .unwrap_or_else(|error| panic!("{preparation}: refusal failed: {error}"));
                assert_eq!(refused.status, TurnStatus::Refused, "{preparation}");
            }
            _ => {
                let plain = core
                    .handle_text("What is the capital of France?", &CancelToken::new())
                    .unwrap_or_else(|error| panic!("{preparation}: plain turn failed: {error}"));
                assert_eq!(plain.status, TurnStatus::Completed, "{preparation}");
            }
        }
        assert_action_asks_for_confirmation(&mut core, preparation);
    }
}

#[test]
fn plain_answer_never_shows_model_tags() {
    let (mut core, _) = core_with_responses(vec![answer_response(
        "<|im_end|>The sky is blue.<|im_end|>",
    )]);
    let turn = core
        .handle_text("What is the colour of the sky?", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.response, "The sky is blue.");
}

#[test]
fn reproduced_plain_questions_never_create_a_pending_confirmation() {
    for (case, input) in [
        ("short question", "How far away in the moon?"),
        (
            "long question",
            "Tell me something interesting about life's math on its missile...",
        ),
        ("long question, short transcript", "What is the difference between?"),
        ("question word contraction without punctuation", "What's the distance to the moon"),
        (
            "question starting at once",
            "What in the capital did in Germany?",
        ),
        ("after a timer", "How far away in the moon?"),
        ("after quiet hours", "How far away in the moon?"),
        ("cats joke", "Tell me an Oakloutcat."),
        (
            "space question",
            "Tell me something interesting about space.",
        ),
        (
            "polite plain question",
            "Can you explain why the sky is blue?",
        ),
    ] {
        let (mut core, handle) = core_with_responses(vec![
            screen_task_response("How far away in the moon?"),
            answer_response("A plain answer."),
        ]);
        let turn = core
            .handle_text(input, &CancelToken::new())
            .unwrap_or_else(|error| panic!("{case} failed: {error}"));
        assert_eq!(turn.status, TurnStatus::Completed, "{case}");
        assert_eq!(turn.route, RouteSource::Model, "{case}");
        assert_eq!(turn.response, "A plain answer.", "{case}");
        assert!(turn.pending.is_none(), "{case}");
        assert!(
            core.status().pending_confirmation.is_none(),
            "{case}: a plain question left a pending confirmation"
        );
        assert_eq!(handle.complete_count(), 2, "{case}: expected one plain-answer retry");
        let retry = handle.last_request().unwrap();
        assert!(retry.tools.is_empty(), "{case}: the plain-answer retry offered tools");
        assert!(
            retry.system_prompt.contains("Answer directly with type response"),
            "{case}: {}",
            retry.system_prompt
        );
        assert!(
            retry.system_prompt.contains("Do not call any tool"),
            "{case}: {}",
            retry.system_prompt
        );
    }
}

#[test]
fn a_plain_question_request_offers_no_tools() {
    let (mut core, handle) = core_with_responses(vec![answer_response("Paris.")]);
    let turn = core
        .handle_text("What is the capital of France?", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.response, "Paris.");
    assert_eq!(handle.complete_count(), 1);
    let request = handle.last_request().unwrap();
    assert!(request.tools.is_empty(), "plain question offered tools");
}

#[test]
fn warm_up_uses_the_plain_question_prompt() {
    let (mut core, handle) = core_with_responses(vec![answer_response("Paris.")]);
    assert!(core
        .warm_up_model(Language::English, &CancelToken::new())
        .unwrap());
    assert_eq!(handle.complete_count(), 1);
    let request = handle.last_request().unwrap();
    assert!(request.tools.is_empty(), "warm-up offered tools");
}

#[test]
fn explicit_action_question_can_still_ask_for_confirmation() {
    let (mut core, _) = core_with_responses(vec![screen_task_response(
        "click the Flush Cache button",
    )]);
    let turn = core
        .handle_text("Can you click the Flush Cache button?", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::ConfirmationRequired);
    assert!(turn.pending.is_some());
    assert!(core.status().pending_confirmation.is_some());
}

#[test]
fn stale_pending_confirmation_does_not_survive_a_plain_question() {
    let (mut core, handle) = core_with_responses(vec![answer_response(
        "The moon is about 384,400 km away.",
    )]);
    let pending = core
        .handle_text("click the Help button", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(core.status().pending_confirmation.is_some());

    let answered = core
        .handle_text("How far away in the moon?", &CancelToken::new())
        .unwrap();
    assert_eq!(answered.status, TurnStatus::Completed);
    assert_eq!(answered.response, "The moon is about 384,400 km away.");
    assert!(
        core.status().pending_confirmation.is_none(),
        "stale pending survived the plain question"
    );
    assert!(answered.pending.is_none());
    assert_eq!(handle.complete_count(), 1);
}

#[test]
fn cancel_stop_and_no_clear_a_pending_confirmation() {
    for answer in ["cancel", "stop", "no"] {
        let (mut core, handle) = core_with_responses(Vec::new());
        let pending = core
            .handle_text("click the Help button", &CancelToken::new())
            .unwrap();
        assert_eq!(pending.status, TurnStatus::ConfirmationRequired, "{answer}");
        let cleared = core
            .handle_text(answer, &CancelToken::new())
            .unwrap_or_else(|error| panic!("{answer} failed: {error}"));
        assert_eq!(cleared.status, TurnStatus::Refused, "{answer}");
        assert!(cleared.pending.is_none(), "{answer}");
        assert!(
            core.status().pending_confirmation.is_none(),
            "{answer}: pending confirmation stayed"
        );
        assert_eq!(handle.complete_count(), 0, "{answer}: no model call expected");
    }
}

#[test]
fn model_echo_task_never_starts_a_desktop_confirmation() {
    let (mut core, handle) = core_with_responses(vec![
        screen_task_response("Read the input text. The user said 'Language: en\\nInput:\\nIn six times.'"),
        answer_response("I did not catch the full question."),
    ]);
    let turn = core
        .handle_text("In six times.", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.route, RouteSource::Model);
    assert_eq!(turn.response, "I did not catch the full question.");
    assert!(turn.pending.is_none());
    assert!(core.status().pending_confirmation.is_none());
    assert_eq!(handle.complete_count(), 2);
    let retry = handle.last_request().unwrap();
    assert!(retry.tools.is_empty(), "plain-answer retry offered tools");
    assert!(!turn.response.contains("Language: en"));
}

#[test]
fn plain_question_retry_only_accepts_a_plain_response() {
    let (mut core, _) = core_with_responses(vec![
        screen_task_response("How far away in the moon?"),
        screen_task_response("How far away in the moon?"),
    ]);
    let error = core
        .handle_text("How far away in the moon?", &CancelToken::new())
        .unwrap_err();
    assert!(matches!(error, jarvis_core::CoreError::InvalidModelOutput(_)), "{error:?}");
    assert!(core.status().pending_confirmation.is_none());
}

#[test]
fn plain_question_model_tool_call_is_retried_as_text() {
    for response in [
        relative_path_tool_response(),
        r#"{"type":"tool_call","tool":"search","arguments":{"query":"capital France"}}"#.to_string(),
    ] {
        let (mut core, handle) = core_with_responses(vec![response, answer_response("Paris.")]);
        let turn = core
            .handle_text("What is the capital of France?", &CancelToken::new())
            .unwrap();
        assert_eq!(turn.status, TurnStatus::Completed);
        assert_eq!(turn.route, RouteSource::Model);
        assert_eq!(turn.response, "Paris.");
        assert!(turn.pending.is_none());
        assert_eq!(handle.complete_count(), 2, "plain question tool call was not retried");
        let retry = handle.last_request().unwrap();
        assert!(retry.tools.is_empty(), "plain-answer retry offered tools");
        assert!(retry.system_prompt.contains("Do not call any tool"));
    }
}

#[test]
fn model_intent_enum_still_has_screen_task() {
    // Keep the model contract explicit next to the routing guard.
    let parsed = jarvis_core::model::parse_model_intent(&screen_task_response("fill this form"))
        .expect("screen task intent");
    assert!(matches!(parsed, ModelIntent::ScreenTask(task) if task == "fill this form"));
}

#[test]
fn addressed_action_question_can_still_ask_for_confirmation() {
    let (mut core, handle) = core_with_responses(vec![screen_task_response(
        "open notepad",
    )]);
    let turn = core
        .handle_text("Jarvis, can you open notepad?", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::ConfirmationRequired);
    let pending = turn.pending.as_ref().expect("pending confirmation");
    assert_eq!(pending.call().expect("tool call").tool, "screen_task");
    assert_eq!(handle.complete_count(), 0, "deterministic route called the model");
}
