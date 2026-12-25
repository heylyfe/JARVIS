//! Chats with coding agents, as the agents' own hooks report them.
//!
//! Each hook call is one JSON object from Claude Code or Codex. It is data
//! from outside: read up to a limit, cut short, and only ever shown as text.
//! What you asked for in full, answers and commands are not kept.

use crate::{atomic_write, how_long_ago};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The most that is read of one report.
pub const MAX_REPORT: u64 = 8 * 1024 * 1024;
const MAX_FILE: u64 = 64 * 1024;
const MAX_TEXT: usize = 160;
const DAY: u64 = 24 * 60 * 60 * 1000;
/// A chat that was quiet this long settles by itself.
const SETTLES_AFTER: u64 = 7 * DAY;
/// Claude Code deletes its own chats after 30 days, so they can't be opened.
const FORGOTTEN_AFTER: u64 = 30 * DAY;
/// Reports of steps that end just after a chat stopped are late, not new work.
const LATE: u64 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|agent| agent.id() == id)
    }

    /// What reopens a chat in a terminal.
    pub fn resume(self, id: &str) -> [String; 3] {
        let how = match self {
            Self::Claude => "--resume",
            Self::Codex => "resume",
        };
        [self.id().into(), how.into(), id.into()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatState {
    Working,
    NeedsYou,
    Finished,
    Failed,
}

/// The program that a chat runs in. The time tells it from a later program
/// that got the same number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    pub id: u32,
    pub started: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chat {
    pub agent: Agent,
    pub id: String,
    pub folder: String,
    /// The first line that you asked, or the name you gave the chat.
    pub title: String,
    pub state: ChatState,
    /// What it waits for, or why it failed.
    pub about: String,
    /// The tool that it asked for, so that another one doesn't answer for it.
    #[serde(default)]
    pub tool: String,
    /// When it last did something, in milliseconds since 1970.
    pub changed: u64,
    #[serde(default)]
    pub ended: bool,
    #[serde(default)]
    pub program: Program,
    #[serde(default)]
    pub window: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// Your turn.
    Chats,
    Working,
    Settled,
}

/// A chat as the window shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub chat: Chat,
    pub section: Section,
    /// It is still running, so its window can come to the front.
    pub open: bool,
}

/// What you decided about a chat. New activity makes it out of date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub settled: bool,
    pub at: u64,
}

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

/// One line without control characters, cut short.
fn plain(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        // Such as the markers around pasted text.
        .find(|line| !line.is_empty() && !line.starts_with('<'))
        .unwrap_or_default();
    // Marks that turn the reading direction can make text look like other text.
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let mut clean: String = line.chars().filter(|c| !hidden(*c)).collect();
    if let Some((cut, _)) = clean.char_indices().nth(MAX_TEXT) {
        clean.truncate(cut);
        clean.push('…');
    }
    clean
}

/// How long ago in milliseconds, in words.
pub fn since(millis: u64) -> String {
    match millis / 60_000 {
        0 => "just now".into(),
        minutes @ 1..=59 => format!("{minutes} min ago"),
        minutes @ 60..=1439 => format!("{} h ago", minutes / 60),
        _ => how_long_ago(Duration::from_millis(millis)),
    }
}

fn safe_id(id: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    // Never something that a program would read as an option.
    (1..=100).contains(&id.len()) && id.chars().all(plain) && !id.starts_with('-')
}

/// What the agent asks. Commands are left out, because they can hold secrets.
fn asks(tool: &str, input: &Value) -> String {
    let question = input["questions"][0]["question"].as_str();
    if let Some(question) = question.map(plain).filter(|text| !text.is_empty()) {
        return question;
    }
    match (tool, input["description"].as_str().map(plain)) {
        ("ExitPlanMode", _) => "Its plan is ready for you".into(),
        (_, Some(why)) if !why.is_empty() => format!("Wants to: {why}"),
        ("", _) => "Waits for your answer".into(),
        ("Bash" | "PowerShell", _) => "Wants to run a command".into(),
        ("Edit" | "Write" | "apply_patch", _) => "Wants to change a file".into(),
        (tool, _) => format!("Wants to use {}", plain(tool)),
    }
}

/// The chat after one report, or `None` when the report changes nothing.
pub fn hear(old: Option<&Chat>, agent: Agent, report: &Value, now: u64) -> Option<Chat> {
    let text = |key: &str| report[key].as_str().unwrap_or_default();
    let id = text("session_id");
    if !safe_id(id) {
        return None;
    }
    let mut chat = old.cloned().unwrap_or_else(|| Chat {
        agent,
        id: id.into(),
        folder: String::new(),
        title: String::new(),
        state: ChatState::Working,
        about: String::new(),
        tool: String::new(),
        changed: now,
        ended: false,
        program: Program::default(),
        window: 0,
    });
    let tool = text("tool_name");
    let helper = !text("agent_id").is_empty();
    let waits = chat.state == ChatState::NeedsYou;
    let (state, about) = match text("hook_event_name") {
        "SessionEnd" => {
            // Closing a chat is not news about it, so a settled one stays settled.
            chat.ended = true;
            return old.map(|_| chat);
        }
        "UserPromptSubmit" if !helper => {
            if chat.title.is_empty() || chat.title.starts_with('/') {
                chat.title = plain(text("prompt"));
            }
            (ChatState::Working, String::new())
        }
        "PermissionRequest" | "PreToolUse" => {
            (ChatState::NeedsYou, asks(tool, &report["tool_input"]))
        }
        "Notification" => match text("notification_type") {
            "elicitation_complete" | "elicitation_response" if waits => {
                (ChatState::Working, String::new())
            }
            "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog" if !waits => {
                (ChatState::NeedsYou, plain(text("message")))
            }
            _ => return None,
        },
        "PostToolUse" | "PostToolUseFailure" => {
            let answered = waits && (chat.tool.is_empty() || chat.tool == tool);
            let again = matches!(chat.state, ChatState::Finished | ChatState::Failed)
                && !helper
                && now.saturating_sub(chat.changed) > LATE;
            if old.is_some() && !answered && !again {
                return None;
            }
            (ChatState::Working, String::new())
        }
        "Stop" if !helper => (ChatState::Finished, String::new()),
        "Interrupt" => (ChatState::Finished, "You stopped it".into()),
        "StopFailure" => {
            let why = plain(text("error")).replace('_', " ");
            (ChatState::Failed, format!("It stopped: {why}"))
        }
        _ => return None,
    };
    chat.tool = match state {
        ChatState::NeedsYou => plain(tool),
        _ => String::new(),
    };
    (chat.state, chat.about) = (state, about);
    if !text("session_title").is_empty() {
        chat.title = plain(text("session_title"));
    }
    let folder: String = text("cwd").chars().take(1000).collect();
    if !folder.is_empty() {
        chat.folder = folder;
    }
    (chat.changed, chat.ended) = (now, false);
    Some(chat)
}

impl Chat {
    pub fn key(&self) -> String {
        format!("{}-{}", self.agent.id(), self.id)
    }

    /// The last part of its folder.
    pub fn project(&self) -> &str {
        let folder = self.folder.trim_end_matches(['\\', '/']);
        folder.rsplit(['\\', '/']).next().unwrap_or_default()
    }

    pub fn label(&self) -> &str {
        match (self.title.as_str(), self.project()) {
            ("", "") => "A chat without a name",
            ("", project) => project,
            (title, _) => title,
        }
    }

    pub fn section(&self, open: bool, mark: Option<Mark>, now: u64) -> Section {
        let mark = mark.filter(|mark| mark.at >= self.changed);
        match (self.state, open) {
            (ChatState::Working, true) => return Section::Working,
            (ChatState::NeedsYou, true) => return Section::Chats,
            _ => {}
        }
        let since = mark.map_or(self.changed, |mark| mark.at);
        let quiet = now.saturating_sub(since) >= SETTLES_AFTER;
        if quiet || mark.is_some_and(|mark| mark.settled) {
            Section::Settled
        } else {
            Section::Chats
        }
    }
}

impl Listed {
    /// Such as "Needs you, 3 minutes ago".
    pub fn status(&self, now: u64) -> String {
        let word = match (self.chat.state, self.open) {
            (ChatState::NeedsYou, true) => "Needs you",
            (ChatState::Working, true) => "Working",
            (ChatState::Failed, _) => "Failed",
            (ChatState::Finished, _) => "Finished",
            // Its window closed before it was done.
            (_, false) => "Closed",
        };
        format!("{word}, {}", since(now.saturating_sub(self.chat.changed)))
    }

    pub fn needs_you(&self) -> bool {
        self.open && self.chat.state == ChatState::NeedsYou
    }

    /// Only a chat that is not busy can move out of the way.
    pub fn can_settle(&self) -> bool {
        self.section == Section::Chats && !self.needs_you()
    }
}

/// One small file for each chat, written by the hook, and one for each mark,
/// written by the window. So neither can undo what the other wrote.
#[derive(Clone, Debug)]
pub struct ChatStore {
    root: PathBuf,
}

impl ChatStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn for_user() -> Result<Self, String> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        Ok(Self::new(PathBuf::from(local).join("LyfeOS").join("Chats")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether a card shows when a chat needs you.
    pub fn cards(&self) -> bool {
        !self.root.join("no-cards").exists()
    }

    pub fn set_cards(&self, on: bool) -> Result<(), String> {
        let path = self.root.join("no-cards");
        let done = match (on, fs::remove_file(&path)) {
            (false, _) => atomic_write(&path, b""),
            (true, Err(error)) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
        done.map_err(|error| format!("Could not change that: {error}"))
    }

    fn path(&self, key: &str, kind: &str) -> PathBuf {
        self.root.join(format!("{key}.{kind}"))
    }

    fn read(path: &Path) -> Option<Chat> {
        if fs::metadata(path).ok()?.len() > MAX_FILE {
            return None;
        }
        let chat: Chat = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        let named = path.file_stem()?.to_str()? == chat.key();
        (safe_id(&chat.id) && named).then_some(chat)
    }

    /// Keeps one report. `who` finds the program and window it came from.
    /// Answers the chat when it changed.
    pub fn report(
        &self,
        agent: Agent,
        report: &Value,
        now: u64,
        who: impl FnOnce() -> (Program, i64),
    ) -> Result<Option<Chat>, String> {
        let id = report["session_id"].as_str().unwrap_or_default();
        if !safe_id(id) {
            return Ok(None);
        }
        let path = self.path(&format!("{}-{id}", agent.id()), "json");
        let Some(mut chat) = hear(Self::read(&path).as_ref(), agent, report, now) else {
            return Ok(None);
        };
        if !chat.ended {
            (chat.program, chat.window) = who();
        }
        let bytes = serde_json::to_vec(&chat).map_err(|error| error.to_string())?;
        atomic_write(&path, &bytes).map_err(|error| error.to_string())?;
        Ok(Some(chat))
    }

    fn mark(&self, key: &str) -> Option<Mark> {
        let text = fs::read_to_string(self.path(key, "mark")).ok()?;
        let (word, at) = text.trim().split_once(' ')?;
        Some(Mark {
            settled: word == "settled",
            at: at.parse().ok()?,
        })
    }

    pub fn settle(&self, chat: &Chat, settled: bool, now: u64) -> Result<(), String> {
        let word = if settled { "settled" } else { "open" };
        let path = self.path(&chat.key(), "mark");
        atomic_write(
            &path,
            format!("{word} {}", now.max(chat.changed)).as_bytes(),
        )
        .map_err(|error| format!("Could not move the chat: {error}"))
    }

    /// Every chat, the ones that need you first and then the newest.
    pub fn load(&self, now: u64, runs: impl Fn(&Chat) -> bool) -> Vec<Listed> {
        let entries = fs::read_dir(&self.root).into_iter().flatten().flatten();
        let mut chats = Vec::new();
        for path in entries.map(|entry| entry.path()) {
            if path.extension().is_none_or(|kind| kind != "json") {
                continue;
            }
            let Some(chat) = Self::read(&path) else {
                continue;
            };
            let open = !chat.ended && runs(&chat);
            if !open && now.saturating_sub(chat.changed) >= FORGOTTEN_AFTER {
                let _ = fs::remove_file(self.path(&chat.key(), "mark"));
                let _ = fs::remove_file(&path);
                continue;
            }
            chats.push(Listed {
                section: chat.section(open, self.mark(&chat.key()), now),
                open,
                chat,
            });
        }
        chats.sort_by(|a, b| {
            let first = |one: &Listed| (!one.needs_you(), std::cmp::Reverse(one.chat.changed));
            first(a)
                .cmp(&first(b))
                .then_with(|| a.chat.id.cmp(&b.chat.id))
        });
        chats
    }
}
