//! Prints files with syntax colours: `cargo run --example hl -- [--light] FILE...`
//! Honours NO_COLOR (https://no-color.org/) by printing plain text.

use std::path::Path;
use syntax_highlight::{highlight, to_ansi, Language};

fn main() {
    let mut theme = "dark";
    let mut status = 0;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--light" => theme = "light",
            "--dark" => theme = "dark",
            "--high-contrast" => theme = "high-contrast",
            path => {
                let text = match std::fs::read_to_string(path) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("hl: {path}: {e}");
                        status = 1;
                        continue;
                    }
                };
                let language = Language::from_path(Path::new(path));
                match language.filter(|_| std::env::var_os("NO_COLOR").is_none()) {
                    Some(lang) => print!(
                        "{}",
                        to_ansi(&text, &highlight(lang, &text), theme).expect("embedded tokens")
                    ),
                    None => print!("{text}"),
                }
            }
        }
    }
    std::process::exit(status);
}
