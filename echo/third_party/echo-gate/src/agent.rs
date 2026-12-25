//! LyfeOS port of `starts_freefall_agent` and `join_continuations` from
//! Echo's Python gate (src/freefall/safety/gate.py at e0195b6), missing
//! from the upstream Rust crate at that commit. Byte offsets throughout.

use std::sync::OnceLock;

use fancy_regex::{Regex, RegexBuilder};
use freefall_pycompat::pattern::{Flags, translate};
use freefall_pycompat::text::is_space;

use crate::deny::normalize_for_deny;
use crate::rules::{Action, LINE_BREAKS};

const BREAKS: &str = "\n\r\x03\x0b\x0c\x1c\x1d\x1e\u{85}\u{2028}\u{2029}";

fn build(p: &str, flags: Flags) -> Regex {
    RegexBuilder::new(&translate(p, flags))
        .backtrack_limit(crate::deny::BACKTRACK_LIMIT)
        .build()
        .expect("agent pattern compiles")
}

fn agent_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let p = format!(
            r#"(?:\A|(?<=[\s;&|(`'"{b}]))
        (?:
            (?:[\w.~:%$-]*[\\/])*(?:python[\d.]*|py)(?:\.exe)?['"]?(?:\s+-[\w.]+)*
            \s+-m\s+(?:freefall|freefall)(?:\.cli)?
          | (?:(?:uvx|pipx\s+run|uv\s+(?:tool\s+)?run)\s+)?
            (?:['"][^'"{b}]*[\\/]|(?:[\w.~:%$-]*[\\/])*)(?:freefall|freefall)(?:-client)?(?:\.exe)?['"]?
        )
        \s+(?:run|serve|connect|mcp)\b"#,
            b = BREAKS
        );
        build(&p, Flags { ignore_case: true, verbose: true, ..Flags::default() })
    })
}

fn command_end() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| build(&format!(r"[;&|`){BREAKS}]"), Flags::default()))
}

fn quoted() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| build(&format!(r#"'[^'{BREAKS}]*'|"[^"{BREAKS}]*""#), Flags::default()))
}

fn checks_off() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        build(
            r#"(?<!\S)(?:--y[\w-]*|--no-c[\w-]*|--confirmations(?:\s+|=)['"]?off\b|--confirm(?:\s+|=)['"]?yes\b)"#,
            Flags { ignore_case: true, ..Flags::default() },
        )
    })
}

fn continuation() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| build(&format!(r"\\[{BREAKS}]"), Flags::default()))
}

fn crlf_continuation() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| build(r"\\\r\n", Flags::default()))
}

/// `re.sub` with an empty replacement; None on an engine error.
fn strip(re: &Regex, text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in re.find_iter(text) {
        let m = m.ok()?;
        out.push_str(&text[last..m.start()]);
        last = m.end();
    }
    out.push_str(&text[last..]);
    Some(out)
}

/// The text as the shell reads it after a backslash before a line break.
/// None when the regex engine gives up (the caller denies).
pub fn join_continuations(text: &str) -> Option<String> {
    strip(continuation(), &strip(crlf_continuation(), text)?)
}

const COMMAND_LEAD: &[char] = &[' ', '\t', '\'', '"', '(', '`'];

fn at_command_position(text: &str, start: usize) -> bool {
    let before = &text[..start];
    let mut j = start;
    for (i, c) in before.char_indices().rev() {
        if COMMAND_LEAD.contains(&c) || is_space(c) {
            j = i;
        } else {
            break;
        }
    }
    let prev = text[..j].chars().next_back();
    match prev {
        None => return true,
        Some(c) if ";&|".contains(c) || LINE_BREAKS.contains(&c) => return true,
        Some('$') if text[j..].starts_with('(') => return true,
        _ => {}
    }
    text[j..start].chars().any(|c| LINE_BREAKS.contains(&c))
}

/// Deny when the text runs a Freefall agent with its checks off, Confirm
/// when it runs one at all, else None. An engine error denies.
pub fn starts_freefall_agent(text: &str) -> Option<Action> {
    let mut seen: Vec<String> = Vec::new();
    for v in [text.to_string(), normalize_for_deny(text)] {
        let Some(t) = strip(continuation(), &v) else { return Some(Action::Deny) };
        if !seen.contains(&t) {
            seen.push(t);
        }
    }
    let mut found = None;
    for t in &seen {
        // Mask separators inside quotes; one ASCII byte for one keeps offsets.
        let mut masked = t.clone().into_bytes();
        for q in quoted().find_iter(t) {
            let Ok(q) = q else { return Some(Action::Deny) };
            for b in &mut masked[q.start()..q.end()] {
                if b";&|`)".contains(b) {
                    *b = b' ';
                }
            }
        }
        let masked = String::from_utf8(masked).expect("ASCII-only edits");
        for m in agent_re().find_iter(t) {
            let Ok(m) = m else { return Some(Action::Deny) };
            let end = match command_end().find_from_pos(&masked, m.end()) {
                Ok(e) => e.map_or(t.len(), |e| e.start()),
                Err(_) => return Some(Action::Deny),
            };
            let args = &t[m.end()..end];
            let off = match checks_off().is_match(args) {
                Ok(b) => b,
                Err(_) => return Some(Action::Deny),
            };
            if at_command_position(t, m.start()) && off {
                return Some(Action::Deny);
            }
            found = Some(Action::Confirm);
        }
    }
    found
}

/// One search of the agent pattern, for the backtracking test: Err when the
/// engine gives up.
pub fn agent_search(text: &str) -> Result<bool, fancy_regex::Error> {
    agent_re().find(text).map(|m| m.is_some())
}
