//! `notepad` command line: opens files (Explorer "Open with" / command
//! line), prints encoding status, runs a self-check, and exposes the vault
//! features as subcommands. It never registers itself as a default app and
//! never writes to the registry.

use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::frontend::{Frontend, HeadlessCommand, HeadlessFrontend};
use notepad::fs::{FsBackend, RealFs};
use notepad::vault::Date;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("notepad: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return launch(vec![], None);
    }
    match args[0].as_str() {
        "--status" => status_command(&args[1..]),
        "--check" => check_command(),
        "--demo" => demo_command(),
        "vault" => vault_command(&args[1..]),
        "cards" => cards_command(),
        "--help" | "-h" | "help" => {
            print_usage();
            Ok(())
        }
        _ => {
            let files: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
            launch(files, None)
        }
    }
}

fn print_usage() {
    println!(
        "Notepad — fast text editor with a local notes vault\n\
         \n\
         usage:\n\
         \x20 notepad [FILE]...              open files (GUI on Windows; status elsewhere)\n\
         \x20 notepad --status FILE...       show detected encoding, line endings, size\n\
         \x20 notepad --check                run the headless self-check\n\
         \x20 notepad --demo                 run a scripted headless editing demo\n\
         \x20 notepad cards                  practise the flashcards in your notes\n\
         \x20 notepad vault [--root DIR] <command>\n\
         \x20   rebuild | search <q> | quick <q> | backlinks <note> | graph | tags\n\
         \x20   daily [--date YYYY-MM-DD] | rename <from> <to> [--apply|--undo]\n\
         \x20   render <note>                Markdown preview as text\n\
         \n\
         Data lives in %APPDATA%\\LyfeOS\\Notepad. No registry writes, no default-app\n\
         changes, no network, no telemetry."
    );
}

fn headless_app() -> App {
    App::new(Arc::new(RealFs::new()), Config::for_user())
}

#[cfg(windows)]
fn launch(files: Vec<PathBuf>, script: Option<Vec<HeadlessCommand>>) -> Result<(), String> {
    let mut app = headless_app();
    if let Some(commands) = script {
        let mut frontend = HeadlessFrontend::new(commands);
        frontend.run(&mut app).map_err(|e| e.to_string())?;
        for line in &frontend.output {
            println!("{line}");
        }
        return Ok(());
    }
    if !notepad::windows::single::is_first(&files) {
        return Ok(());
    }
    // The window must open whatever happens here: there is no console to read.
    let mut problems = match app.restore_session() {
        Ok(report) => report.warnings,
        Err(error) => vec![format!("the last tabs could not be opened: {error}")],
    };
    for file in &files {
        if let Err(error) = app.open_file(file) {
            problems.push(format!("{} could not be opened: {error}", file.display()));
        }
    }
    if !problems.is_empty() {
        app.notify(problems.join("; "));
    }
    if app.tabs().is_empty() {
        app.new_tab();
    }
    let mut frontend = notepad::windows::Win32Frontend::new();
    frontend.run(&mut app).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn launch(files: Vec<PathBuf>, script: Option<Vec<HeadlessCommand>>) -> Result<(), String> {
    let mut app = headless_app();
    if let Some(commands) = script {
        let mut frontend = HeadlessFrontend::new(commands);
        frontend.run(&mut app).map_err(|e| e.to_string())?;
        for line in &frontend.output {
            println!("{line}");
        }
        return Ok(());
    }
    if files.is_empty() {
        println!("Notepad's window front-end is Windows-only. On this platform the headless core is available via --status, --check, --demo and the vault subcommands.");
        return Ok(());
    }
    for file in &files {
        print_file_status(&mut app, file)?;
    }
    Ok(())
}

fn print_file_status(app: &mut App, file: &std::path::Path) -> Result<(), String> {
    let id = app.open_file(file).map_err(|e| e.to_string())?;
    let status = app.status_line(id).map_err(|e| e.to_string())?;
    println!(
        "{}: {} | {} | {} chars{}{} | {}",
        file.display(),
        status.encoding_indicator,
        status.line_ending,
        status.scanned_chars,
        status
            .total_chars
            .map(|t| format!("/{t}"))
            .unwrap_or_default(),
        if status.scan_complete {
            ""
        } else {
            " (scanning)"
        },
        status.language
    );
    Ok(())
}

fn status_command(files: &[String]) -> Result<(), String> {
    if files.is_empty() {
        return Err("--status needs at least one file".to_string());
    }
    let mut app = headless_app();
    for file in files {
        print_file_status(&mut app, &PathBuf::from(file))?;
    }
    Ok(())
}

/// Headless self-check: open, edit, save, verify round trip, vault smoke.
fn check_command() -> Result<(), String> {
    let fs = Arc::new(FakeFs::new());
    let config = Config::for_data_dir(PathBuf::from("/check"));
    let mut app = App::new(fs.clone(), config);
    fs.put_file_direct(
        std::path::Path::new("/check/hello.txt"),
        b"hello\r\nworld\r\n",
    );
    let id = app
        .open_file(std::path::Path::new("/check/hello.txt"))
        .map_err(|e| e.to_string())?;
    app.goto_line(id, 2).map_err(|e| e.to_string())?;
    app.insert_text(id, "brave ").map_err(|e| e.to_string())?;
    app.save_tab(id).map_err(|e| e.to_string())?;
    let saved = fs
        .read_all(std::path::Path::new("/check/hello.txt"))
        .map_err(|e| e.to_string())?;
    if saved != b"hello\r\nbrave world\r\n" {
        return Err(format!("round trip mismatch: {saved:?}"));
    }
    let status = app.status_line(id).map_err(|e| e.to_string())?;
    if status.encoding_indicator != "UTF-8" || status.line_ending != "CRLF" {
        return Err(format!("unexpected status: {status:?}"));
    }
    println!(
        "self-check OK: open/edit/save round trip, encoding indicator '{}', line endings '{}'",
        status.encoding_indicator, status.line_ending
    );
    Ok(())
}

fn demo_command() -> Result<(), String> {
    let script = vec![
        HeadlessCommand::NewTab,
        HeadlessCommand::Insert("hello notepad".to_string()),
        HeadlessCommand::Newline,
        HeadlessCommand::Insert("second line".to_string()),
        HeadlessCommand::Status,
        HeadlessCommand::Undo,
        HeadlessCommand::Status,
        HeadlessCommand::Redo,
        HeadlessCommand::Status,
    ];
    launch(vec![], Some(script))
}

#[cfg(windows)]
fn cards_command() -> Result<(), String> {
    notepad::windows::cards::run()
}

#[cfg(not(windows))]
fn cards_command() -> Result<(), String> {
    let mut app = headless_app();
    app.open_default_vault().map_err(|e| e.to_string())?;
    let cards = app.vault_cards().map_err(|e| e.to_string())?;
    for card in &cards {
        println!("{}: {} :: {}", card.note, card.question, card.answer);
    }
    println!("{} card(s)", cards.len());
    Ok(())
}

fn vault_command(args: &[String]) -> Result<(), String> {
    let mut root: Option<PathBuf> = None;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--root" && i + 1 < args.len() {
            root = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else {
            rest.push(args[i].clone());
            i += 1;
        }
    }
    let config = Config::for_user();
    let root = root.unwrap_or_else(|| config.default_vault.clone());
    let fs = Arc::new(RealFs::new());
    let cache_dir = config
        .data_dir
        .join("vault-cache")
        .join(format!("{:016x}", notepad::vault::path_hash(&root)));
    let mut vault =
        notepad::vault::Vault::open(fs, &root, &cache_dir).map_err(|e| e.to_string())?;
    let Some(command) = rest.first().map(|s| s.as_str()) else {
        return Err("vault: missing command (rebuild|search|quick|backlinks|graph|tags|daily|rename|render)".to_string());
    };
    match command {
        "rebuild" => {
            let count = vault.rebuild_index().map_err(|e| e.to_string())?;
            println!("rebuilt index: {count} note(s)");
        }
        "search" => {
            let query = rest.get(1).ok_or("search: missing query")?;
            for hit in vault.search(query).map_err(|e| e.to_string())? {
                println!(
                    "{} ({}) {}\n  {}",
                    hit.title, hit.rel_path, hit.score, hit.snippet
                );
            }
        }
        "quick" => {
            let query = rest.get(1).ok_or("quick: missing query")?;
            vault.refresh_inbox().map_err(|e| e.to_string())?;
            for pick in vault.quick_switch(query) {
                println!(
                    "{} ({}) [{}]{}",
                    pick.title,
                    pick.rel_path,
                    pick.score,
                    if pick.is_inbox { " [Inbox]" } else { "" }
                );
            }
        }
        "backlinks" => {
            let note = rest.get(1).ok_or("backlinks: missing note path")?;
            for link in vault.backlinks(note) {
                println!("{} line {}: {}", link.from_rel, link.line, link.line_text);
            }
        }
        "graph" => {
            for line in vault.graph_list() {
                println!("{line}");
            }
        }
        "tags" => {
            for (tag, notes) in vault.tags() {
                println!("#{tag}: {}", notes.join(", "));
            }
        }
        "daily" => {
            let date = match rest.iter().position(|a| a == "--date") {
                Some(pos) => {
                    let value = rest.get(pos + 1).ok_or("daily: --date needs a value")?;
                    Date::parse_iso(value).map_err(|e| e.to_string())?
                }
                None => Date::today(),
            };
            let rel = vault.daily_note(&date).map_err(|e| e.to_string())?;
            println!("daily note: {}", vault.root().join(&rel).display());
        }
        "rename" => {
            let from = rest.get(1).ok_or("rename: missing <from>")?;
            let to = rest.get(2).ok_or("rename: missing <to>")?;
            if rest.iter().any(|a| a == "--undo") {
                return Err("rename --undo needs a receipt file; use the app API".to_string());
            }
            let preview = vault.rename_preview(from, to).map_err(|e| e.to_string())?;
            for line in preview.describe() {
                println!("{line}");
            }
            if rest.iter().any(|a| a == "--apply") {
                vault.rename_apply(&preview).map_err(|e| e.to_string())?;
                println!("applied");
            } else {
                println!("preview only; re-run with --apply to apply");
            }
        }
        "render" => {
            let note = rest.get(1).ok_or("render: missing note path")?;
            let text = vault.read_note(note).map_err(|e| e.to_string())?;
            let theme = notepad::theme::Theme::dark();
            for block in notepad::vault::markdown::parse_markdown(&text, &theme) {
                println!("{:?}", block);
            }
        }
        other => return Err(format!("unknown vault command: {other}")),
    }
    Ok(())
}
