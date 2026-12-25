mod common;

use std::process::Command;

fn notepad_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_notepad"))
}

#[test]
fn cli_check_self_test_passes() {
    let output = notepad_bin().arg("--check").output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("self-check OK"), "{stdout}");
}

#[test]
fn cli_status_shows_encoding_indicator() {
    let dir = std::env::temp_dir().join(format!("notepad-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sample.txt");
    std::fs::write(&file, b"hello\r\nworld\r\n").unwrap();
    let output = notepad_bin()
        .env("APPDATA", dir.join("data"))
        .arg("--status")
        .arg(&file)
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("UTF-8"), "{stdout}");
    assert!(stdout.contains("CRLF"), "{stdout}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cli_status_detects_utf16() {
    let dir = std::env::temp_dir().join(format!("notepad-cli16-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sample16.txt");
    let bytes = notepad::encoding::encode(notepad::Encoding::Utf16Le, true, "hi\r\n").unwrap();
    std::fs::write(&file, &bytes).unwrap();
    let output = notepad_bin()
        .env("APPDATA", dir.join("data"))
        .arg("--status")
        .arg(&file)
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("UTF-16 LE (BOM)"), "{stdout}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cli_vault_rebuild_search_and_daily() {
    let dir = std::env::temp_dir().join(format!("notepad-vault-{}", std::process::id()));
    let root = dir.join("vault");
    let data = dir.join("data");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Note.md"), b"# Note\n\nsearchable keyword\n").unwrap();

    // Point the app data dir at a temp location via APPDATA (used by
    // Config::for_user on all platforms when set).
    let output = notepad_bin()
        .env("APPDATA", &data)
        .arg("vault")
        .arg("--root")
        .arg(&root)
        .arg("rebuild")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("rebuilt index: 1 note(s)"), "{stdout}");

    let output = notepad_bin()
        .env("APPDATA", &data)
        .arg("vault")
        .arg("--root")
        .arg(&root)
        .arg("search")
        .arg("searchable")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Note.md"), "{stdout}");

    let output = notepad_bin()
        .env("APPDATA", &data)
        .arg("vault")
        .arg("--root")
        .arg(&root)
        .arg("daily")
        .arg("--date")
        .arg("2026-12-21")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(root.join("Daily/2026-12-21.md").exists());
    let daily = std::fs::read_to_string(root.join("Daily/2026-12-21.md")).unwrap();
    assert_eq!(daily, "# 2026-12-21\n\n");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cli_vault_rename_preview_and_apply() {
    let dir = std::env::temp_dir().join(format!("notepad-ren-{}", std::process::id()));
    let root = dir.join("vault");
    let data = dir.join("data");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Old.md"), b"# Old\n").unwrap();
    std::fs::write(root.join("a.md"), b"see [[Old]]\n").unwrap();

    let output = notepad_bin()
        .env("APPDATA", &data)
        .arg("vault")
        .arg("--root")
        .arg(&root)
        .arg("rename")
        .arg("Old.md")
        .arg("New.md")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("preview only"), "{stdout}");
    // Preview did not touch disk.
    assert!(root.join("Old.md").exists());

    let output = notepad_bin()
        .env("APPDATA", &data)
        .arg("vault")
        .arg("--root")
        .arg(&root)
        .arg("rename")
        .arg("Old.md")
        .arg("New.md")
        .arg("--apply")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(root.join("New.md").exists());
    assert!(!root.join("Old.md").exists());
    let a = std::fs::read_to_string(root.join("a.md")).unwrap();
    assert_eq!(a, "see [[New]]\n");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cli_demo_runs_headless_script() {
    let dir = std::env::temp_dir().join(format!("notepad-demo-{}", std::process::id()));
    let output = notepad_bin()
        .env("APPDATA", &dir)
        .arg("--demo")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Untitled-1"), "{stdout}");
    assert!(stdout.contains("UTF-8"), "{stdout}");
}

#[test]
fn cli_help_lists_commands() {
    let output = notepad_bin().arg("--help").output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("--status"));
    assert!(stdout.contains("vault"));
}
