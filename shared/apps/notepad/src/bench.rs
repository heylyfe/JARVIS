//! `notepad-bench`: honest performance measurements for the headless core.
//!
//! Measures, on the machine that runs it:
//! - cold open of a large file (time until the first chunk is readable),
//! - full scan time of that file,
//! - keystroke latency (insert char, average / p95 / max over N samples),
//! - find-next latency,
//! - atomic save time,
//! - vault index rebuild over generated notes.
//!
//! By default the benchmark runs against the in-memory fake filesystem,
//! which measures core logic only and is NOT a disk benchmark. Pass
//! `--real` to run against the real filesystem in a temp dir. Numbers are
//! only valid for the platform they were produced on; this binary prints
//! the platform and never claims Windows numbers when run elsewhere. Run
//! with `--release` for meaningful figures.

use notepad::buffer::Buffer;
use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::find::FindOptions;
use notepad::fs::{FsBackend, RealFs};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let real = args.iter().any(|a| a == "--real");
    let size_mb: u64 = args
        .iter()
        .find(|a| a.parse::<u64>().is_ok())
        .and_then(|a| a.parse().ok())
        .unwrap_or(100);
    println!(
        "notepad-bench on {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "profile: {}",
        if cfg!(debug_assertions) {
            "debug (numbers not representative)"
        } else {
            "release"
        }
    );
    println!(
        "backend: {}",
        if real {
            "RealFs (real disk, temp dir)"
        } else {
            "FakeFs (in-memory; NOT disk numbers)"
        }
    );
    println!("target large file: {size_mb} MB\n");

    let fake = Arc::new(FakeFs::new());
    let fs: Arc<dyn FsBackend> = if real {
        Arc::new(RealFs::new())
    } else {
        fake.clone()
    };
    let root = if real {
        std::env::temp_dir().join(format!("notepad-bench-{}", std::process::id()))
    } else {
        PathBuf::from("/bench")
    };
    let put = |path: &Path, data: &[u8]| {
        if real {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            fs.write_atomic(path, data).unwrap();
        } else {
            fake.put_file_direct(path, data);
        }
    };
    let path = root.join("big.txt");
    let line =
        "The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs.\n";
    let line_bytes = line.len() as u64;
    let lines = (size_mb * 1024 * 1024) / line_bytes;
    let mut content = String::with_capacity((lines * line_bytes) as usize);
    for i in 0..lines {
        content.push_str(&format!("{i:08} {line}"));
    }
    let byte_len = content.len() as u64;
    put(&path, content.as_bytes());
    println!(
        "generated {:.1} MB file ({} lines)",
        byte_len as f64 / 1e6,
        lines
    );

    // Cold open: time to open + first chunk readable.
    let start = Instant::now();
    let (mut buffer, detection) = Buffer::open_file(fs.clone(), &path).expect("open");
    buffer.scan_step(1).expect("first chunk");
    let first = buffer.slice(0, 1000).expect("first slice");
    let cold_open = start.elapsed();
    println!(
        "cold open (detect + first chunk + 1000 chars): {:?} [{}]",
        cold_open,
        detection.indicator()
    );
    println!("  first chars: {:?}", &first[..first.len().min(40)]);
    if !real {
        let bytes_read = fake.bytes_read();
        println!(
            "  bytes read from disk so far: {bytes_read} ({:.2}% of file)",
            100.0 * bytes_read as f64 / byte_len as f64
        );
    }

    // Full scan.
    if !real {
        fake.clear_read_log();
    }
    let start = Instant::now();
    let total = buffer.scan_all().expect("scan all");
    let scan = start.elapsed();
    println!("full scan of {total} chars: {:?}", scan);

    // Keystroke latency: single-char inserts at spread positions.
    let samples = 200;
    let mut latencies = Vec::with_capacity(samples);
    let len = buffer.scanned_len();
    for i in 0..samples {
        let pos = (i * 7919) % len.max(1);
        let start = Instant::now();
        buffer.insert(pos, "x").expect("insert");
        latencies.push(start.elapsed());
    }
    report_latencies("keystroke (single-char insert)", &latencies);

    // Find-next latency over the whole document.
    let text = buffer.text().expect("text");
    let start = Instant::now();
    let m =
        notepad::find::find_next(&text, "liquor", 0, &FindOptions::default(), false).expect("find");
    let find = start.elapsed();
    println!(
        "find-next over {} chars: {:?} (match at {:?})",
        text.chars().count(),
        find,
        m.map(|m| m.start)
    );

    // Atomic save through the editor app.
    let config = Config::for_data_dir(root.join("data"));
    let mut app = App::new(fs.clone(), config);
    let id = app.open_file(&path).expect("app open");
    app.insert_text(id, "edited ").expect("edit");
    let start = Instant::now();
    app.save_tab(id).expect("save");
    let save = start.elapsed();
    println!(
        "atomic save of edited {:.1} MB file: {:?}",
        fs.meta(&path).map(|m| m.len_bytes).unwrap_or(0) as f64 / 1e6,
        save
    );

    // Vault index rebuild over generated notes.
    let vault_root = root.join("vault");
    let cache = root.join("cache");
    for i in 0..500 {
        let note = format!(
            "# Note {i}\n\nTags: #topic{i} #even\n\nSee [[Note {}]] and [[Note {}]].\n\nBody text about topic {i} with keywords alpha beta gamma.\n",
            (i + 1) % 500,
            (i + 7) % 500
        );
        put(&vault_root.join(format!("Note{i}.md")), note.as_bytes());
    }
    let start = Instant::now();
    let vault = notepad::vault::Vault::open(fs.clone(), &vault_root, &cache).expect("vault open");
    let rebuild = start.elapsed();
    println!(
        "vault open + index rebuild over 500 notes: {:?} ({} notes indexed)",
        rebuild,
        vault.notes().len()
    );
    let start = Instant::now();
    let hits = vault.search("alpha beta").expect("search");
    let search = start.elapsed();
    println!(
        "vault full-text search 'alpha beta': {:?} ({} hits)",
        search,
        hits.len()
    );
    let start = Instant::now();
    let picks = vault.quick_switch("note 42");
    let quick = start.elapsed();
    println!(
        "quick switcher 'note 42': {:?} ({} picks, top: {})",
        quick,
        picks.len(),
        picks.first().map(|p| p.title.as_str()).unwrap_or("-")
    );

    if real {
        std::fs::remove_dir_all(&root).ok();
    }
    println!(
        "\nnote: numbers above were measured on {} {} only; they are NOT Windows numbers.",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
}

fn report_latencies(label: &str, latencies: &[std::time::Duration]) {
    let mut sorted = latencies.to_vec();
    sorted.sort();
    let sum: std::time::Duration = sorted.iter().sum();
    let avg = sum / sorted.len() as u32;
    let p95 = sorted[sorted.len() * 95 / 100];
    let max = sorted[sorted.len() - 1];
    println!(
        "{label}: n={} avg={:?} p95={:?} max={:?}",
        sorted.len(),
        avg,
        p95,
        max
    );
}
