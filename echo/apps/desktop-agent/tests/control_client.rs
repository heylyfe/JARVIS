use desktop_agent::control::ControlClient;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[test]
fn control_client_preserves_the_token_authenticated_guide_wire() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let directory = std::env::temp_dir().join(format!(
        "desktop-agent-control-client-{}-{:?}",
        std::process::id(),
        thread::current().id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let endpoint = directory.join("control.json");
    std::fs::write(
        &endpoint,
        json!({"port": port, "token": "fake-test-token"}).to_string(),
    )
    .unwrap();
    let (send, receive) = mpsc::channel();
    let server = thread::spawn(move || {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            send.send(request.clone()).unwrap();
            let value = match request["op"].as_str().unwrap() {
                "run_task" => json!({
                    "task_id": 7,
                    "title": "open my inbox",
                    "state": "running",
                    "notes": [],
                    "origin": "model",
                    "outcome": null
                }),
                "task_status" => json!({
                    "task_id": 7,
                    "title": "open my inbox",
                    "state": "done",
                    "notes": [],
                    "origin": "model",
                    "outcome": "completed"
                }),
                "stop" => json!({"stopped": true}),
                other => panic!("unexpected op {other}"),
            };
            let reply = format!("{}\n", json!({"value": value}));
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
    let client = ControlClient::new(endpoint);
    let started = client.run_task("open my inbox").unwrap();
    assert_eq!(started["task_id"], 7);
    assert_eq!(started["state"], "running");
    let status = client.task_status(7).unwrap();
    assert_eq!(status["outcome"], "completed");
    assert_eq!(client.stop().unwrap()["stopped"], true);
    server.join().unwrap();

    let requests: Vec<Value> = receive.iter().collect();
    assert_eq!(requests.len(), 3);
    assert!(requests
        .iter()
        .all(|request| request["token"] == "fake-test-token"));
    assert_eq!(requests[0]["op"], "run_task");
    assert_eq!(requests[0]["mode"], "guide");
    assert_eq!(requests[0]["text"], "open my inbox");
    assert_eq!(requests[1]["op"], "task_status");
    assert_eq!(requests[1]["id"], 7);
    assert_eq!(requests[2]["op"], "stop");
    assert!(requests[2].get("id").is_none());
    std::fs::remove_dir_all(directory).unwrap();
}
