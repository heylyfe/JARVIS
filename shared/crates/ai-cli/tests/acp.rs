//! A pretend program that speaks the Agent Client Protocol, as a shell script.
#![cfg(unix)]

use ai_cli::{Acp, Folder};
use std::time::Duration;

const START: &str = r#"
read line; echo 'a notice that is not JSON'
echo '{"id":0,"result":{"agentCapabilities":{"promptCapabilities":{"image":true}}}}'
read line
echo '{"id":1,"result":{"sessionId":"s1","configOptions":[{"id":"model","type":"select","currentValue":"a","options":[{"value":"a","name":"A"},{"value":"b","name":"B"}]}]}}'
read line
case "$line" in *'"configId":"model"'*'"value":"b"'*) echo '{"id":2,"result":{"configOptions":[]}}';; *) exit 1;; esac
read line
"#;

fn ask(then: &str) -> (Result<(), String>, String) {
    let folder = Folder::new().unwrap();
    let script = folder.write("agent.sh", format!("{START}{then}").as_bytes());
    let command = format!("sh \"{}\"", script.unwrap().display());
    let mut text = String::new();
    let limit = Duration::from_secs(5);
    let mut agent = Acp::start(&command, "b", limit, &|| Ok(())).unwrap();
    assert_eq!(agent.models.len(), 2);
    let picture = Some("cGlj".into());
    let answer = agent.ask("hi", picture, &|| Ok(()), &mut |piece| {
        text.push_str(piece);
        Ok(())
    });
    (answer, text)
}

#[test]
fn an_answer_comes_in_pieces_without_the_thoughts() {
    let (answer, text) = ask(r#"
case "$line" in *'"data":"cGlj"'*) ;; *) exit 1;; esac
echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hmm"}}}}'
echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"key "}}}}'
echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"enter"}}}}'
echo '{"id":3,"result":{"stopReason":"end_turn"}}'
"#);
    assert_eq!((answer, text.as_str()), (Ok(()), "key enter"));
}

#[test]
fn a_program_that_uses_a_tool_or_asks_to_is_stopped() {
    for line in [
        r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"1"}}}"#,
        r#"{"id":9,"method":"session/request_permission","params":{"options":[]}}"#,
    ] {
        let (answer, _) = ask(&format!("echo '{line}'\nsleep 5"));
        assert!(answer.unwrap_err().contains("its own tools"));
    }
    let (answer, _) = ask("echo '{\"id\":9,\"method\":\"fs/read_text_file\"}'\nsleep 5");
    assert!(answer.unwrap_err().contains("does not give"));
    let (answer, _) = ask("echo '{\"id\":3,\"error\":{\"code\":-32000,\"message\":\"no\"}}'");
    assert!(answer.unwrap_err().contains("sign in to it first"));
}
