//! A stand-in background app for `tests/session.rs`. It crashes the first time
//! it runs, then stays until a file called `leave` appears beside it.

#[cfg(windows)]
fn main() {
    use std::io::Write;
    let folder = std::env::current_exe().unwrap();
    let folder = folder.parent().unwrap();
    let pipe = std::fs::read_to_string(folder.join("pipe.txt")).unwrap();
    let runs = folder.join("runs.txt");
    let earlier = std::fs::read_to_string(&runs).unwrap_or_default();
    std::fs::File::options()
        .create(true)
        .append(true)
        .open(&runs)
        .and_then(|mut file| writeln!(file, "run"))
        .unwrap();

    let _events = session_core::watch(&pipe, Some("probe")).unwrap();
    if earlier.is_empty() {
        std::process::exit(7);
    }
    while !folder.join("leave").exists() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[cfg(not(windows))]
fn main() {}
