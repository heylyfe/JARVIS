use desktop_agent::{check_lines, control, Brain, LinesPlanner, Planner};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;

fn brain() -> Brain {
    Brain::new(Box::new(LinesPlanner))
}

#[test]
fn gate_allows_safe_and_flags_risky_lines() {
    let c = check_lines("press ctrl+t\npress alt+f4\nhello there");
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!(c[0].verdict, "allow");
    assert_ne!(c[1].verdict, "allow", "{c:?}");
}

#[test]
fn run_task_then_status_like_echo() {
    let mut b = brain();
    let r = b.handle(&json!({"op": "run_task", "text": "press ctrl+t", "mode": "guide"}));
    let id = r["value"]["task_id"].as_u64().unwrap();
    assert_eq!(r["value"]["outcome"], "completed");
    let s = b.handle(&json!({"op": "task_status", "id": id}));
    assert!(s["value"]["notes"][0]
        .as_str()
        .unwrap()
        .contains("not sent"));
    assert_eq!(
        b.handle(&json!({"op": "tasks"}))["value"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn plain_language_needs_input_with_lines_planner() {
    let r = brain().handle(&json!({"op": "run_task", "text": "show me my unread mail"}));
    assert_eq!(r["value"]["outcome"], "needs_input");
}

#[test]
fn drive_is_refused() {
    let mut b = brain();
    assert!(
        b.handle(&json!({"op": "set_mode", "mode": "drive"}))["error"]
            .as_str()
            .unwrap()
            .contains("consent")
    );
    assert!(
        b.handle(&json!({"op": "run_task", "text": "press ctrl+t", "mode": "drive"}))["error"]
            .is_string()
    );
}

#[test]
fn custom_planner_plugs_in() {
    struct P;
    impl Planner for P {
        fn plan(&mut self, _: &str) -> Result<String, String> {
            Ok("press ctrl+l\ntype \"lyfeos\"".into())
        }
    }
    let r = Brain::new(Box::new(P)).handle(&json!({"op": "run_task", "text": "search lyfeos"}));
    assert_eq!(r["value"]["notes"].as_array().unwrap().len(), 2);
}

fn send(port: u16, req: Value) -> Value {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all((req.to_string() + "\n").as_bytes()).unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn control_port_speaks_echo_wire() {
    let dir = std::env::temp_dir().join(format!("da-{}", std::process::id()));
    let path = dir.join("control-8765.json");
    let token = control::new_token();
    let (l, endpoint) = control::bind(&path, &token).unwrap();
    std::thread::spawn(move || control::serve(l, token, brain()));
    let ep: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let port = ep["port"].as_u64().unwrap() as u16;
    let tok = ep["token"].as_str().unwrap().to_string();
    // Exactly what Workspaces' EchoAgent sends (PR 101).
    let r = send(
        port,
        json!({"op": "run_task", "text": "press ctrl+t", "mode": "guide", "token": tok}),
    );
    assert!(r["value"]["task_id"].is_u64(), "{r}");
    let bad = send(port, json!({"op": "tasks", "token": "nope"}));
    assert_eq!(bad["error"], "unauthorized");
    // A second brain must not take over a live endpoint.
    assert!(control::bind(&path, "x").is_err());
    drop(endpoint);
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(dir);
}
