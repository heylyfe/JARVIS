use serde_json::json;
use std::process::Command;

#[test]
fn history_cli_is_local_bounded_and_can_forget_without_deleting_macros() {
    let root = std::env::temp_dir().join(format!("desktop-agent-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let entries = (1..=25)
        .map(|id| {
            json!({
                "task_id": id,
                "title": format!("task {id}"),
                "result": "completed",
                "mode": "guide"
            })
        })
        .collect::<Vec<_>>();
    std::fs::write(
        root.join("history.json"),
        json!({"version": 1, "entries": entries}).to_string(),
    )
    .unwrap();
    std::fs::write(root.join("macros.json"), "{\"version\":1,\"macros\":[]}").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_desktop-agent"))
        .arg("history")
        .env("DESKTOP_AGENT_STATE_DIR", &root)
        .env("USERPROFILE", &root)
        .env("HOME", &root)
        .env("FREEFALL_PORT", "9")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines = stdout.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 20, "{stdout}");
    assert!(lines.first().unwrap().starts_with("6\t"), "{stdout}");
    assert!(lines.last().unwrap().starts_with("25\t"), "{stdout}");

    let output = Command::new(env!("CARGO_BIN_EXE_desktop-agent"))
        .arg("forget-history")
        .env("DESKTOP_AGENT_STATE_DIR", &root)
        .env("USERPROFILE", &root)
        .env("HOME", &root)
        .env("FREEFALL_PORT", "9")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(!root.join("history.json").exists());
    assert!(root.join("macros.json").exists());
    std::fs::remove_dir_all(root).unwrap();
}
