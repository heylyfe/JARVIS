use serde_json::{json, Value};
use std::path::Path;
use workspaces_app::chats::{hear, Agent, Chat, ChatState, ChatStore, Program, Section};
use workspaces_app::connect::{change, handler, link, set, Link};

const DAY: u64 = 24 * 60 * 60 * 1000;
const NOW: u64 = 100 * DAY;

fn report(event: &str, more: Value) -> Value {
    let mut report = json!({
        "session_id": "abc-123", "cwd": r"C:\work\lyfeos", "hook_event_name": event,
    });
    for (key, value) in more.as_object().unwrap() {
        report[key] = value.clone();
    }
    report
}

fn play(events: &[(&str, Value)]) -> Chat {
    let mut chat = None;
    for (step, (event, more)) in events.iter().enumerate() {
        let now = NOW + step as u64;
        let next = hear(
            chat.as_ref(),
            Agent::Claude,
            &report(event, more.clone()),
            now,
        );
        chat = next.or(chat);
    }
    chat.unwrap()
}

#[test]
fn a_chat_works_waits_and_finishes() {
    let ask = (
        "UserPromptSubmit",
        json!({"prompt": "Fix the login\nplease"}),
    );
    let bash = json!({"tool_name": "Bash", "tool_input": {
        "command": "curl -H 'token: SECRET'", "description": "Ask the server"
    }});
    let wants = ("PermissionRequest", bash.clone());

    let chat = play(std::slice::from_ref(&ask));
    assert_eq!(
        (chat.state, chat.label()),
        (ChatState::Working, "Fix the login")
    );
    assert_eq!(chat.project(), "lyfeos");

    let chat = play(&[ask.clone(), wants.clone()]);
    assert_eq!(chat.state, ChatState::NeedsYou);
    assert_eq!(chat.about, "Wants to: Ask the server");
    assert!(!serde_json::to_string(&chat).unwrap().contains("SECRET"));

    // A step beside it does not answer for you, its own step does.
    let other = ("PostToolUse", json!({"tool_name": "Read"}));
    let chat = play(&[ask.clone(), wants.clone(), other]);
    assert_eq!(chat.state, ChatState::NeedsYou);
    let own = ("PostToolUse", bash);
    let chat = play(&[ask.clone(), wants, own.clone()]);
    assert_eq!((chat.state, chat.about.as_str()), (ChatState::Working, ""));

    // A step that ends late does not start a finished chat again.
    let chat = play(&[ask.clone(), ("Stop", json!({})), own]);
    assert_eq!(chat.state, ChatState::Finished);
    let limit = ("StopFailure", json!({"error": "rate_limit"}));
    let chat = play(&[ask.clone(), limit]);
    assert_eq!(
        (chat.state, chat.about.as_str()),
        (ChatState::Failed, "It stopped: rate limit")
    );
    // A helper that stops is not the chat.
    let chat = play(&[ask, ("Stop", json!({"agent_id": "x"}))]);
    assert_eq!(chat.state, ChatState::Working);
}

#[test]
fn reports_are_only_ever_plain_short_text() {
    let long = format!(
        "<pasted_content id=\"1\">\n\u{202e}\u{1b}[31m{}",
        "a".repeat(5000)
    );
    let chat = play(&[("UserPromptSubmit", json!({"prompt": long}))]);
    assert!(chat.title.starts_with("[31maaa") && chat.title.chars().count() <= 161);
    let question = json!({"tool_name": "AskUserQuestion", "tool_input": {
        "questions": [{"question": "Which colour?"}]
    }});
    assert_eq!(play(&[("PreToolUse", question)]).about, "Which colour?");
    for id in ["", "--help", "../x", "a b", "a&b", &"a".repeat(101)] {
        let bad = report("Stop", json!({"session_id": id}));
        assert_eq!(hear(None, Agent::Codex, &bad, NOW), None, "{id}");
    }
    assert_eq!(hear(None, Agent::Codex, &json!([1]), NOW), None);
}

#[test]
fn settled_chats_come_back_when_something_happens() {
    let folder = tempfile::tempdir().unwrap();
    let store = ChatStore::new(folder.path().join("chats"));
    let who = || (Program { id: 7, started: 1 }, 42);
    let tell = |event: &str, now: u64| {
        store.report(
            Agent::Claude,
            &report(event, json!({"prompt": "Hello"})),
            now,
            who,
        )
    };
    let look = |now: u64, runs: bool| store.load(now, |_| runs).remove(0);

    tell("UserPromptSubmit", NOW).unwrap().unwrap();
    let one = look(NOW, true);
    assert_eq!(
        (one.section, one.can_settle(), one.chat.window),
        (Section::Working, false, 42)
    );
    // Its program is gone, so it can't be working.
    let one = look(NOW, false);
    assert_eq!(
        (one.section, one.status(NOW)),
        (Section::Chats, "Closed, just now".into())
    );

    tell("Stop", NOW + 1).unwrap().unwrap();
    let one = look(NOW + 1, true);
    assert!(one.section == Section::Chats && one.can_settle());
    store.settle(&one.chat, true, NOW + 2).unwrap();
    assert_eq!(look(NOW + 2, true).section, Section::Settled);
    // Closing it is not news.
    tell("SessionEnd", NOW + 3).unwrap().unwrap();
    assert_eq!(look(NOW + 3, true).section, Section::Settled);
    store.settle(&one.chat, false, NOW + 4).unwrap();
    assert_eq!(look(NOW + 4, true).section, Section::Chats);
    // Quiet for a week.
    assert_eq!(look(NOW + 7 * DAY, true).section, Section::Chats);
    assert_eq!(look(NOW + 4 + 7 * DAY, true).section, Section::Settled);

    store.settle(&one.chat, true, NOW + 5).unwrap();
    tell("UserPromptSubmit", NOW + 6).unwrap().unwrap();
    assert_eq!(look(NOW + 6, true).section, Section::Working);
    // One that waits for you never settles by itself.
    tell("PermissionRequest", NOW + 7).unwrap().unwrap();
    let one = look(NOW + 20 * DAY, true);
    assert!(one.needs_you() && one.section == Section::Chats && !one.can_settle());
    // Forgotten when the agent has forgotten it too.
    assert!(store.load(NOW + 31 * DAY, |_| false).is_empty());
    assert!(store.load(NOW, |_| true).is_empty());

    std::fs::write(folder.path().join("chats/claude-x.json"), "nonsense").unwrap();
    assert!(store.load(NOW, |_| true).is_empty());
    assert!(store.cards());
    store.set_cards(false).unwrap();
    store.set_cards(false).unwrap();
    assert!(!store.cards());
    store.set_cards(true).unwrap();
    store.set_cards(true).unwrap();
    assert!(store.cards());
}

#[test]
fn an_agent_keeps_its_own_settings() {
    let hook = Path::new(r"C:\Users\A B\bin\workspaces-hook.exe");
    let own = r#"{
  "zeta": 1,
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "my-own"
          }
        ]
      }
    ],
    "Empty": []
  },
  "alpha": "é"
}
"#;
    for agent in Agent::ALL {
        for text in [own, "{}\n", "{\n  \"hooks\": {}\n}\n"] {
            let on = change(text, agent, Some(hook)).unwrap();
            assert_eq!(link(&on), Link::On);
            // Twice is the same as once.
            assert_eq!(change(&on, agent, Some(hook)).unwrap(), on);
            let off = change(&on, agent, None).unwrap();
            assert_eq!(link(&off), Link::Off);
            if text == own {
                assert_eq!(off, own);
                assert!(on.contains("my-own"));
            }
        }
        let on = change("", agent, Some(hook)).unwrap();
        assert_eq!(change(&on, agent, None).unwrap(), "{}\n");
        for broken in [
            "// note\n{}",
            "[]",
            "{\"hooks\": 3}",
            "{\"hooks\": {\"Stop\": 3}}",
        ] {
            assert!(change(broken, agent, Some(hook)).is_err(), "{broken}");
        }
    }
    assert_eq!(
        handler(Agent::Codex, hook)["command"],
        "cmd.exe /d /c \"C:\\Users\\A B\\bin\\workspaces-hook.exe\" codex"
    );
    let off = change("{\"disableAllHooks\": true}", Agent::Claude, Some(hook)).unwrap();
    assert_eq!(link(&off), Link::Blocked);

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("new/settings.json");
    set(&file, Agent::Claude, None).unwrap();
    assert!(!file.exists());
    set(&file, Agent::Claude, Some(hook)).unwrap();
    assert_eq!(link(&std::fs::read_to_string(&file).unwrap()), Link::On);
}
