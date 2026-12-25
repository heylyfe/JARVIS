//! Prints the models of the programs on this PC, or of one ACP command.

use ai_cli::{Cli, KNOWN};
use std::time::Duration;

fn main() {
    let given = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let mut all = vec![("Claude Code", Cli::ClaudeCode), ("Codex", Cli::Codex)];
    all.extend(KNOWN.iter().map(|k| (k.name, Cli::Acp(k.command.into()))));
    if !given.is_empty() {
        all = vec![(given.as_str(), Cli::Acp(given.clone()))];
    }
    for (name, cli) in all.into_iter().filter(|(_, cli)| cli.installed()) {
        println!("{name}: {:#?}", cli.models(Duration::from_secs(20)));
    }
}
